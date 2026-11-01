use super::ENCODING;
use crate::{dsp::ChannelLayout, format::IntegerPcmFormat};
use serde_json::{Value, json};
/// Immutable metadata bound into the transferred byte digest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Context {
    track: String,
    stream_id: [u8; 16],
    epoch: u64,
    first: u64,
    format: IntegerPcmFormat,
}
fn track(reference: &str) -> Result<(), String> {
    if reference.len() > 3500
        || !reference
            .strip_prefix("track:")
            .is_some_and(|v| !v.is_empty())
        || reference.chars().any(char::is_control)
    {
        return Err("Invalid integer PCM track identity.".into());
    }
    Ok(())
}
/// Build a bounded explicit start request; original precision never negotiates DSP or f32 fallback.
pub fn start_request(reference: &str, interactive: bool, window_ms: u32) -> Result<String, String> {
    track(reference)?;
    if !(1000..=5000).contains(&window_ms) || (!interactive && window_ms != 1000) {
        return Err("Invalid integer PCM ACK window.".into());
    }
    let mut value =
        json!({"type":"start","track":reference,"normalize":"off","pcm_encoding":ENCODING});
    if interactive {
        value["interactive"] = json!(true);
        value["pcm_window_ms"] = json!(window_ms);
    }
    let text = value.to_string();
    if text.len() > 4096 {
        return Err("Integer PCM start exceeds the control-message budget.".into());
    }
    Ok(text)
}
impl Context {
    /// Admit native source geometry and an exact source-frame origin, before serialization.
    pub fn new(
        track_id: &str,
        epoch: u64,
        first_source_frame: u64,
        format: IntegerPcmFormat,
    ) -> Result<Self, String> {
        track(track_id)?;
        use ring::rand::SecureRandom;
        let mut stream_id = [0; 16];
        ring::rand::SystemRandom::new()
            .fill(&mut stream_id)
            .map_err(|_| "Cannot allocate integer PCM stream identity.")?;
        Ok(Self {
            stream_id,
            track: track_id.into(),
            epoch,
            first: first_source_frame,
            format,
        })
    }
    /// Fresh identity per source transfer, distinct even for the same track and epoch.
    pub fn stream_id(&self) -> [u8; 16] {
        self.stream_id
    }
    pub fn format(&self) -> IntegerPcmFormat {
        self.format
    }
    pub fn epoch(&self) -> u64 {
        self.epoch
    }
    pub fn first_source_frame(&self) -> u64 {
        self.first
    }
    pub fn track(&self) -> &str {
        &self.track
    }
    /// Nested descriptor; the outer authenticated format frame remains the source owner’s envelope.
    pub fn document(&self) -> Value {
        json!({"version":1,"stream_id":crate::integrity::hex(&self.stream_id),"track":self.track,"epoch":self.epoch,"first_source_frame":self.first,"sample_rate":self.format.sample_rate(),"channels":self.format.channels(),"valid_bits":self.format.bits_per_sample(),"channel_mask":self.format.layout().mask()})
    }
    /// Parse a descriptor against independently expected selection/epoch and its outer format.
    pub fn from_format(value: &Value, reference: &str, epoch: u64) -> Result<Self, String> {
        let descriptor = &value["integer_pcm"];
        let keys = [
            "version",
            "stream_id",
            "track",
            "epoch",
            "first_source_frame",
            "sample_rate",
            "channels",
            "valid_bits",
            "channel_mask",
        ];
        let obj = descriptor
            .as_object()
            .filter(|v| v.len() == keys.len() && v.keys().all(|k| keys.contains(&k.as_str())))
            .ok_or("Invalid integer PCM descriptor.")?;
        let n = |key| {
            obj.get(key)
                .and_then(Value::as_u64)
                .ok_or("Missing integer PCM geometry.")
        };
        let rate = u32::try_from(n("sample_rate")?).map_err(|_| "Invalid integer PCM rate.")?;
        let bits = u32::try_from(n("valid_bits")?).map_err(|_| "Invalid integer PCM precision.")?;
        let layout = match (n("channels")?, n("channel_mask")?) {
            (1, 1) => ChannelLayout::MONO,
            (2, 3) => ChannelLayout::STEREO,
            _ => return Err("Unsupported integer PCM layout.".into()),
        };
        if n("version")? != 1
            || n("epoch")? != epoch
            || descriptor["track"] != reference
            || value["type"] != "format"
            || value["encoding"] != ENCODING
            || value["track"] != reference
            || value["sample_rate"] != rate
            || value["channels"] != layout.channels()
            || value
                .get("epoch")
                .is_some_and(|v| v.as_u64() != Some(epoch))
            || value["pcm_integrity"] != "integer_sha256_v1"
            || value.get("client_dsp").is_some()
        {
            return Err("Integer PCM selection/epoch/format mismatch.".into());
        }
        let format = IntegerPcmFormat::new(rate, layout, bits).map_err(|e| e.to_string())?;
        track(reference)?;
        let id = descriptor["stream_id"]
            .as_str()
            .filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or("Invalid integer PCM stream identity.")?;
        let mut stream_id = [0; 16];
        for (i, byte) in stream_id.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&id[i * 2..i * 2 + 2], 16)
                .map_err(|_| "Invalid integer PCM stream identity.")?;
        }
        Ok(Self {
            track: reference.into(),
            stream_id,
            epoch,
            first: n("first_source_frame")?,
            format,
        })
    }
    /// Validate the history receipt on this authenticated single-source socket.
    /// Legacy Aède receipts have no epoch; data/EOF proof and native completion
    /// must already be checked by the caller. This is not a transport/device proof.
    pub fn validate_recorded(&self, value: &Value) -> Result<(), String> {
        if value["type"] != "recorded"
            || value["ms_played"].as_u64().is_none()
            || value["completed"].as_bool().is_none()
            || value
                .get("epoch")
                .is_some_and(|v| v.as_u64() != Some(self.epoch))
            || value
                .get("track")
                .is_some_and(|v| v.as_str() != Some(self.track.as_str()))
            || value.get("index").is_some_and(|v| v.as_u64() != Some(0))
        {
            return Err("Invalid single-source integer history receipt.".into());
        }
        Ok(())
    }
    pub(super) fn canonical(&self) -> Vec<u8> {
        let mut bytes = b"aede.integer-pcm.v1\0".to_vec();
        bytes.extend(self.stream_id);
        bytes.extend((self.track.len() as u32).to_le_bytes());
        bytes.extend(self.track.as_bytes());
        bytes.extend(self.epoch.to_le_bytes());
        bytes.extend(self.first.to_le_bytes());
        bytes.extend(self.format.sample_rate().to_le_bytes());
        bytes.extend(self.format.channels().to_le_bytes());
        bytes.extend(self.format.bits_per_sample().to_le_bytes());
        bytes.extend(self.format.layout().mask().unwrap_or(0).to_le_bytes());
        bytes
    }
}
