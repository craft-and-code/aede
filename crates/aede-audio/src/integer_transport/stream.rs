use super::packet::{header, packet};
use super::{Context, HEADER, MAX_MESSAGE};
use crate::integrity::TransportDigest;
use serde_json::{Value, json};
struct State {
    context: Context,
    hash: TransportDigest,
    frames: u64,
    closed: bool,
    failed: bool,
}
impl State {
    fn new(context: Context) -> Result<Self, String> {
        let mut hash = TransportDigest::new(context.epoch(), 1)?;
        hash.push(context.epoch(), &context.canonical())?;
        Ok(Self {
            context,
            hash,
            frames: 0,
            closed: false,
            failed: false,
        })
    }
    fn open(&self) -> Result<(), String> {
        if self.closed || self.failed {
            Err("Integer PCM transfer is terminal.".into())
        } else {
            Ok(())
        }
    }
    fn position(&self) -> Result<u64, String> {
        self.context
            .first_source_frame()
            .checked_add(self.frames)
            .ok_or_else(|| "Integer PCM range overflow.".into())
    }
    fn footer(&self) -> Result<Value, String> {
        let end = self.position()?;
        let mut hash = self.hash.clone();
        let mut suffix = b"aede.integer-pcm.end.v1\0".to_vec();
        suffix.extend(self.frames.to_le_bytes());
        suffix.extend(end.to_le_bytes());
        hash.push(self.context.epoch(), &suffix)?;
        Ok(
            json!({"version":1,"epoch":self.context.epoch(),"frames":self.frames,"source_end_frame":end,"sha256":hash.digest()}),
        )
    }
    fn advance(&mut self, frames: u64, packet: &[u8]) -> Result<(), String> {
        let next = self
            .frames
            .checked_add(frames)
            .ok_or("Integer PCM frame overflow.")?;
        self.context
            .first_source_frame()
            .checked_add(next)
            .ok_or("Integer PCM range overflow.")?;
        self.hash.push(self.context.epoch(), &packet[HEADER..])?;
        self.frames = next;
        Ok(())
    }
}
/// Sender of bounded whole frames. Geometry, ordered PCM and terminal range bind the digest.
pub struct Encoder(State);
impl Encoder {
    pub fn new(context: Context) -> Result<Self, String> {
        State::new(context).map(Self)
    }
    pub fn context(&self) -> &Context {
        &self.0.context
    }
    pub fn frames(&self) -> u64 {
        self.0.frames
    }
    pub fn max_frames(&self) -> usize {
        (MAX_MESSAGE - HEADER) / (4 * usize::from(self.context().format().channels()))
    }
    /// Encode canonical signed values without scaling, packing truncation or float conversion.
    pub fn encode(&mut self, samples: &[i32]) -> Result<Vec<u8>, String> {
        let result = self.encode_inner(samples);
        if result.is_err() {
            self.0.failed = true;
        }
        result
    }
    fn encode_inner(&mut self, samples: &[i32]) -> Result<Vec<u8>, String> {
        self.0.open()?;
        let format = self.context().format();
        let channels = usize::from(format.channels());
        if samples.is_empty()
            || !samples.len().is_multiple_of(channels)
            || samples.len() / channels > self.max_frames()
            || samples.iter().any(|v| !format.contains(*v))
        {
            return Err("Invalid integer PCM source block.".into());
        }
        let frames = samples.len() / channels;
        let payload: Vec<u8> = samples.iter().flat_map(|v| v.to_le_bytes()).collect();
        let packet = packet(
            self.context().stream_id(),
            self.context().epoch(),
            self.0.position()?,
            frames as u32,
            &payload,
        );
        self.0.advance(frames as u64, &packet)?;
        Ok(packet)
    }
    /// Seal once after the producer’s successful source EOF; never call this for decode failure.
    pub fn finish(&mut self) -> Result<Value, String> {
        self.0.open()?;
        let value = self.0.footer()?;
        self.0.closed = true;
        Ok(value)
    }
}
/// Receiver which never resumes a failed epoch or treats an unsealed prefix as verified.
pub struct Receiver(State);
impl Receiver {
    pub fn new(context: Context) -> Result<Self, String> {
        State::new(context).map(Self)
    }
    pub fn context(&self) -> &Context {
        &self.0.context
    }
    pub fn frames(&self) -> u64 {
        self.0.frames
    }
    /// Validate a whole WebSocket binary message before returning original signed samples.
    pub fn receive(&mut self, packet: &[u8]) -> Result<Vec<i32>, String> {
        let result = self.receive_inner(packet);
        if result.is_err() {
            self.0.failed = true;
        }
        result
    }
    fn receive_inner(&mut self, packet: &[u8]) -> Result<Vec<i32>, String> {
        self.0.open()?;
        let format = self.context().format();
        let h = header(packet, usize::from(format.channels()))?;
        if h.stream_id != self.context().stream_id()
            || h.epoch != self.context().epoch()
            || h.first != self.0.position()?
        {
            return Err("Integer PCM epoch or sequence mismatch.".into());
        }
        let samples: Vec<_> = packet[HEADER..]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| i32::from_le_bytes(*b))
            .collect();
        if samples.iter().any(|v| !format.contains(*v)) {
            return Err("Integer PCM exceeds its declared valid precision.".into());
        }
        self.0.advance(u64::from(h.frames), packet)?;
        Ok(samples)
    }
    /// Verify a terminal envelope and complete ordered coverage, independently of device playback.
    pub fn finish(&mut self, envelope: &Value) -> Result<(), String> {
        let result = (|| {
            self.0.open()?;
            let footer = &envelope["integer_pcm"];
            if envelope["type"] != "eof"
                || envelope["frames"].as_u64() != Some(self.frames())
                || envelope
                    .get("epoch")
                    .is_some_and(|v| v.as_u64() != Some(self.context().epoch()))
                || footer.as_object().is_none_or(|v| v.len() != 5)
                || footer["version"] != 1
                || footer["epoch"].as_u64() != Some(self.context().epoch())
                || footer["frames"].as_u64() != Some(self.frames())
                || footer["source_end_frame"].as_u64() != Some(self.0.position()?)
            {
                return Err("Integer PCM EOF coverage mismatch.".into());
            }
            let expected = footer["sha256"]
                .as_str()
                .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .ok_or("Invalid integer PCM digest.")?;
            if self.0.footer()?["sha256"].as_str() != Some(expected.to_ascii_lowercase().as_str()) {
                return Err("Integer PCM SHA-256 mismatch.".into());
            }
            Ok(())
        })();
        if result.is_err() {
            self.0.failed = true;
        } else {
            self.0.closed = true;
        }
        result
    }
    pub fn verified(&self) -> bool {
        self.0.closed && !self.0.failed
    }
}
