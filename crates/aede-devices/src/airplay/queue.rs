//! Unified media-control stream used by current AirPlay 2 receivers instead of legacy /play.
use super::player::{dictionary, integer, text};
use super::{
    crypto,
    wire::{self, Wire},
};

pub(super) fn supported(info: &plist::Value) -> bool {
    info.as_dictionary()
        .and_then(|d| d.get("features"))
        .and_then(plist::Value::as_unsigned_integer)
        .is_some_and(|bits| bits & (1 << 38) != 0)
}
pub(super) struct Queue {
    stream: u64,
}
impl Queue {
    pub(super) fn prepare(wire: &mut Wire, target: &str, address: &str) -> Result<Self, String> {
        let stream = dictionary([
            (
                "clientUUID",
                text(&crypto::identifier()?.to_ascii_uppercase()),
            ),
            (
                "clientTypeUUID",
                text("A6B27562-B43A-4F2D-B75F-82391E250194"),
            ),
            ("channelID", text(&format!("{address}-RCS-1"))),
            ("controlType", integer(1)),
            ("type", integer(130)),
        ]);
        let body = dictionary([("streams", plist::Value::Array(vec![stream]))]);
        let reply = wire.checked(
            "SETUP",
            target,
            &[("Content-Type", "application/x-apple-binary-plist")],
            &wire::encode(&body)?,
        )?;
        let value = wire::plist(&reply)?;
        let streams = value
            .as_dictionary()
            .and_then(|d| d.get("streams"))
            .and_then(plist::Value::as_array)
            .filter(|streams| streams.len() == 1)
            .ok_or("AirPlay receiver omitted its URL control stream")?;
        let stream = streams[0]
            .as_dictionary()
            .and_then(|d| d.get("streamID"))
            .and_then(plist::Value::as_unsigned_integer)
            .filter(|id| *id > 0)
            .ok_or("AirPlay receiver omitted its URL control stream ID")?;
        Ok(Self { stream })
    }
    fn command(&self, wire: &mut Wire, command: plist::Value) -> Result<(), String> {
        let body = dictionary([(
            "params",
            dictionary([("data", plist::Value::Data(wire::encode(&command)?))]),
        )]);
        let stream = self.stream.to_string();
        let bytes = wire.checked(
            "POST",
            "/command",
            &[
                ("User-Agent", "AirPlay/870.14.1"),
                ("Content-Type", "application/x-apple-binary-plist"),
                ("X-Apple-ProtocolVersion", "1"),
                ("X-Apple-StreamID", &stream),
            ],
            &wire::encode(&body)?,
        )?;
        if !bytes.is_empty() {
            let value = wire::plist(&bytes)?;
            let value = payload(&value)?;
            if let Some(d) = value.as_dictionary()
                && (d
                    .get("errorCode")
                    .and_then(plist::Value::as_signed_integer)
                    .is_some_and(|c| c != 0)
                    || d.get("status")
                        .and_then(plist::Value::as_string)
                        .is_some_and(|s| s != "NoError")
                    || d.contains_key("error"))
            {
                return Err("AirPlay receiver refused a URL control command".into());
            }
        }
        Ok(())
    }
    pub(super) fn load(&self, wire: &mut Wire, url: &str) -> Result<(), String> {
        let id = crypto::identifier()?.to_ascii_uppercase();
        // Live HLS has no file start position. Some video-v2 receivers stay in
        // their loading state when the same playlist is advertised as a file.
        let invalid_time = dictionary([
            ("flags", integer(0)),
            ("value", integer(0)),
            ("epoch", integer(0)),
            ("timescale", integer(0)),
        ]);
        let item = dictionary([
            ("uuid", text(&id)),
            ("mediaType", text("streaming")),
            ("Content-Location", text(url)),
            ("timeToPausePlayback", invalid_time.clone()),
            ("timeToPauseBuffering", invalid_time),
        ]);
        for command in [
            dictionary([("type", text("insertPlayQueueItem")), ("item", item)]),
            dictionary([
                ("type", text("setProperty")),
                ("property", text("isInterestedInDateRange")),
                ("value", true.into()),
                ("item", dictionary([("uuid", text(&id))])),
            ]),
            dictionary([
                ("type", text("setProperty")),
                ("property", text("actionAtItemEnd")),
                ("value", integer(1)),
            ]),
            dictionary([("type", text("setRate")), ("rate", plist::Value::Real(1.0))]),
        ] {
            self.command(wire, command)?;
        }
        Ok(())
    }
    pub(super) fn stop(&self, wire: &mut Wire) -> Result<(), String> {
        self.command(wire, dictionary([("type", text("stop"))]))
    }
}
fn payload(value: &plist::Value) -> Result<plist::Value, String> {
    if let Some(bytes) = value
        .as_dictionary()
        .and_then(|d| d.get("params"))
        .and_then(plist::Value::as_dictionary)
        .and_then(|d| d.get("data"))
        .and_then(plist::Value::as_data)
    {
        wire::plist(bytes)
    } else {
        Ok(value.clone())
    }
}
/// Only an authenticated playbackState event can announce actual remote playback.
#[derive(Default, Clone, Copy)]
pub(super) struct Events {
    pub(super) reads: u64,
    pub(super) started: bool,
    pub(super) ended: bool,
}
impl Events {
    pub(super) fn observe(&mut self, bytes: &[u8]) -> Result<(), String> {
        if bytes.is_empty() {
            return Ok(());
        }
        let value = wire::plist(bytes)?;
        let value = payload(&value)?;
        let Some(d) = value.as_dictionary() else {
            return Err("invalid AirPlay event dictionary".into());
        };
        if d.get("type").and_then(plist::Value::as_string) != Some("playbackState") {
            return Ok(());
        }
        let state = d
            .get("params")
            .and_then(plist::Value::as_dictionary)
            .and_then(|d| d.get("playbackState"))
            .and_then(plist::Value::as_string)
            .or_else(|| d.get("name").and_then(plist::Value::as_string))
            .ok_or("AirPlay playback event omitted its state")?;
        self.reads = self.reads.saturating_add(1);
        match state.to_ascii_lowercase().as_str() {
            "playing" => self.started = true,
            "stopped" | "idle" if self.started => self.ended = true,
            "failed" | "error" => return Err("AirPlay receiver reported a media error".into()),
            _ => {}
        }
        Ok(())
    }
}
