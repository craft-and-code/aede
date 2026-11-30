//! Bounded HTTP/RTSP and HAP framing on one exact private peer, off every audio thread.
use super::crypto::Channel;
use std::{
    collections::{BTreeMap, VecDeque},
    io::{Read, Write},
    net::{Ipv4Addr, TcpStream},
    sync::{Arc, atomic::AtomicBool},
    time::{Duration, Instant},
};
const BODY: usize = 256 * 1024;
const HEADER: usize = 16 * 1024;
const TIMEOUT: Duration = Duration::from_secs(6);
pub(super) struct Response {
    pub(super) status: u16,
    pub(super) body: Vec<u8>,
}
struct Message {
    first: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}
pub(super) struct Wire {
    stream: TcpStream,
    cipher: Option<Channel>,
    buffered: VecDeque<u8>,
    usable: bool,
    sequence: u32,
    stopped: Arc<AtomicBool>,
    session: Option<String>,
    remote: Option<(String, String)>,
}
impl Wire {
    pub(super) fn connect(
        bind: Ipv4Addr,
        endpoint: &str,
        stopped: Arc<AtomicBool>,
    ) -> Result<Self, String> {
        super::super::validate_ip(bind)?;
        super::cancelled(&stopped)?;
        let peer = super::endpoint(endpoint)?;
        let stream = TcpStream::connect_timeout(&peer.into(), Duration::from_secs(3))
            .map_err(|_| "cannot connect to the AirPlay receiver")?;
        if stream
            .local_addr()
            .map_err(|_| "AirPlay local address unavailable")?
            .ip()
            != bind
        {
            return Err("AirPlay receiver uses another local interface".into());
        }
        stream
            .set_nodelay(true)
            .map_err(|_| "AirPlay socket configuration failed")?;
        Ok(Self {
            stream,
            cipher: None,
            buffered: VecDeque::new(),
            usable: true,
            sequence: 0,
            stopped,
            session: None,
            remote: None,
        })
    }
    pub(super) fn encrypt(&mut self, write: [u8; 32], read: [u8; 32]) -> Result<(), String> {
        if self.cipher.is_some() || !self.buffered.is_empty() {
            return Err("AirPlay encryption was already configured".into());
        }
        self.cipher = Some(Channel::new(write, read));
        Ok(())
    }
    pub(super) fn session(&mut self, id: &str) -> Result<(), String> {
        if id.len() != 36 || id.bytes().any(|b| !b.is_ascii_hexdigit() && b != b'-') {
            return Err("invalid AirPlay session identity".into());
        }
        self.remote = Some((
            format!("{:016X}", u64::from_be_bytes(super::crypto::random()?)),
            u32::from_be_bytes(super::crypto::random()?).to_string(),
        ));
        self.session = Some(id.into());
        Ok(())
    }
    // Only teardown on this already-authenticated connection survives the caller's cancellation.
    pub(super) fn begin_cleanup(&mut self) {
        self.stopped = Arc::new(AtomicBool::new(false));
    }
    fn remaining(&self, deadline: Instant) -> Result<Duration, String> {
        // Finish an already-sent response before owned teardown; cancellation mid-frame
        // would desynchronise this connection and prevent a trustworthy Stop reply.
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("AirPlay operation timed out".into());
        }
        Ok(remaining.min(Duration::from_millis(200)))
    }
    fn raw_read(&mut self, bytes: &mut [u8], deadline: Instant) -> Result<(), String> {
        let mut at = 0;
        while at < bytes.len() {
            let remaining = self.remaining(deadline)?;
            self.stream
                .set_read_timeout(Some(remaining))
                .map_err(|_| "AirPlay timeout configuration failed")?;
            match self.stream.read(&mut bytes[at..]) {
                Ok(0) => return Err("AirPlay connection closed".into()),
                Ok(count) => at += count,
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::TimedOut
                            | std::io::ErrorKind::WouldBlock
                            | std::io::ErrorKind::Interrupted
                    ) => {}
                Err(_) => return Err("AirPlay receiver read failed".into()),
            }
        }
        Ok(())
    }
    fn read(&mut self, bytes: &mut [u8], deadline: Instant) -> Result<(), String> {
        if self.cipher.is_none() {
            return self.raw_read(bytes, deadline);
        }
        let mut at = 0;
        while at < bytes.len() {
            if self.buffered.is_empty() {
                let mut header = [0; 2];
                self.raw_read(&mut header, deadline)?;
                let count = usize::from(u16::from_le_bytes(header));
                if !(1..=1024).contains(&count) {
                    return Err("invalid AirPlay frame length".into());
                }
                let mut body = vec![0; count + 16];
                self.raw_read(&mut body, deadline)?;
                let plain = self
                    .cipher
                    .as_mut()
                    .ok_or("AirPlay encryption unavailable")?
                    .decode(header, &body)?;
                self.buffered.extend(plain);
            }
            while at < bytes.len() {
                let Some(byte) = self.buffered.pop_front() else {
                    break;
                };
                bytes[at] = byte;
                at += 1;
            }
        }
        Ok(())
    }
    fn write(&mut self, bytes: &[u8], deadline: Instant) -> Result<(), String> {
        let encrypted = self.cipher.as_mut().map(|c| c.encode(bytes)).transpose()?;
        let bytes = encrypted.as_deref().unwrap_or(bytes);
        let mut at = 0;
        while at < bytes.len() {
            self.stream
                .set_write_timeout(Some(self.remaining(deadline)?))
                .map_err(|_| "AirPlay timeout configuration failed")?;
            match self.stream.write(&bytes[at..]) {
                Ok(0) => return Err("AirPlay connection closed".into()),
                Ok(n) => at += n,
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::TimedOut
                            | std::io::ErrorKind::WouldBlock
                            | std::io::ErrorKind::Interrupted
                    ) => {}
                Err(_) => return Err("AirPlay receiver write failed".into()),
            }
        }
        Ok(())
    }
    fn message(&mut self, deadline: Instant) -> Result<Message, String> {
        let mut bytes = Vec::new();
        while !bytes.ends_with(b"\r\n\r\n") {
            if bytes.len() >= HEADER {
                return Err("AirPlay headers exceed the limit".into());
            }
            let mut byte = [0];
            self.read(&mut byte, deadline)?;
            bytes.push(byte[0]);
        }
        let text = std::str::from_utf8(&bytes).map_err(|_| "invalid AirPlay response headers")?;
        let mut lines = text.split("\r\n");
        let first = lines.next().ok_or("missing AirPlay response")?.to_string();
        let mut headers = BTreeMap::new();
        for line in lines.filter(|line| !line.is_empty()) {
            let (key, value) = line.split_once(':').ok_or("invalid AirPlay header")?;
            if key.is_empty()
                || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                || value.bytes().any(|b| b < 32 && b != 9)
                || headers.len() >= 64
                || headers
                    .insert(key.to_ascii_lowercase(), value.trim().to_string())
                    .is_some()
            {
                return Err("invalid or duplicated AirPlay header".into());
            }
        }
        if headers.contains_key("transfer-encoding") {
            return Err("unsupported AirPlay transfer encoding".into());
        }
        let length = headers
            .get("content-length")
            .map(|v| v.parse::<usize>())
            .transpose()
            .map_err(|_| "invalid AirPlay body length")?
            .unwrap_or(0);
        if length > BODY {
            return Err("AirPlay body exceeds the limit".into());
        }
        let mut body = vec![0; length];
        self.read(&mut body, deadline)?;
        Ok(Message {
            first,
            headers,
            body,
        })
    }
    pub(super) fn request(
        &mut self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &[u8],
    ) -> Result<Response, String> {
        self.request_as(method, path, headers, body, None)
    }
    fn request_as(
        &mut self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &[u8],
        protocol: Option<&str>,
    ) -> Result<Response, String> {
        super::cancelled(&self.stopped)?;
        if !self.usable {
            return Err("AirPlay control stream is no longer synchronized".into());
        }
        if !["GET", "POST", "SETUP", "RECORD", "TEARDOWN"].contains(&method)
            || path.len() > 2048
            || !(path.starts_with('/') || path.starts_with("rtsp://"))
            || path.bytes().any(|b| b <= 32 || b >= 127)
            || body.len() > BODY
        {
            return Err("invalid AirPlay control request".into());
        }
        let deadline = Instant::now() + TIMEOUT;
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or("AirPlay sequence exhausted")?;
        let protocol = protocol.unwrap_or(if matches!(method, "GET" | "POST") {
            "HTTP/1.1"
        } else {
            "RTSP/1.0"
        });
        let mut request = format!(
            "{method} {path} {protocol}\r\nCSeq: {}\r\nConnection: keep-alive\r\nContent-Length: {}\r\n",
            self.sequence,
            body.len()
        );
        if !headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("User-Agent"))
        {
            request.push_str("User-Agent: AirPlay/550.10\r\n");
        }
        // Scope URL commands to their media session, not the RTSP setup or legacy state query.
        if matches!(path, "/play" | "/command")
            && let Some(session) = &self.session
        {
            request.push_str(&format!("X-Apple-Session-ID: {session}\r\n"));
        }
        if (protocol == "RTSP/1.0" || path == "/command")
            && let Some((identity, active)) = &self.remote
        {
            request.push_str(&format!(
                "DACP-ID: {identity}\r\nClient-Instance: {identity}\r\nActive-Remote: {active}\r\n"
            ));
        }
        for &(name, value) in headers {
            if name.is_empty()
                || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                || value.len() > 512
                || value.bytes().any(|b| !(32..127).contains(&b))
                || ["content-length", "cseq", "connection", "x-apple-session-id"]
                    .contains(&name.to_ascii_lowercase().as_str())
            {
                return Err("invalid AirPlay request header".into());
            }
            request.push_str(&format!("{name}: {value}\r\n"));
        }
        request.push_str("\r\n");
        let mut raw = request.into_bytes();
        raw.extend(body);
        // Only a complete, valid final reply makes another exchange safe. A timeout,
        // framing error or wrong CSeq can leave an old reply queued ahead of Stop.
        self.usable = false;
        self.write(&raw, deadline)?;
        let response = self.message(deadline)?;
        let parts: Vec<_> = response.first.split_whitespace().collect();
        if parts.len() < 2 || !["HTTP/1.0", "HTTP/1.1", "RTSP/1.0"].contains(&parts[0]) {
            return Err("invalid AirPlay response status".into());
        }
        let status = parts[1]
            .parse::<u16>()
            .map_err(|_| "invalid AirPlay status code")?;
        if !(200..=599).contains(&status)
            || response
                .headers
                .get("cseq")
                .is_some_and(|v| v.parse::<u32>().ok() != Some(self.sequence))
        {
            return Err("unexpected AirPlay response sequence".into());
        }
        self.usable = true;
        Ok(Response {
            status,
            body: response.body,
        })
    }
    pub(super) fn checked(
        &mut self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &[u8],
    ) -> Result<Vec<u8>, String> {
        let response = self.request(method, path, headers, body)?;
        if !(200..300).contains(&response.status) {
            return Err(refusal(method, path, response.status));
        }
        Ok(response.body)
    }
    pub(super) fn checked_rtsp(
        &mut self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &[u8],
    ) -> Result<Vec<u8>, String> {
        let response = self.request_as(method, path, headers, body, Some("RTSP/1.0"))?;
        if !(200..300).contains(&response.status) {
            return Err(refusal(method, path, response.status));
        }
        Ok(response.body)
    }
    /// Optional feedback is disabled only after an explicit unsupported-operation reply.
    pub(super) fn feedback(&mut self) -> Result<bool, String> {
        let response = self.request_as("POST", "/feedback", &[], &[], Some("RTSP/1.0"))?;
        match response.status {
            200..=299 => Ok(true),
            404 | 405 | 501 => Ok(false),
            status => Err(refusal("POST", "/feedback", status)),
        }
    }
    pub(super) fn event(&mut self) -> Result<Option<Vec<u8>>, String> {
        super::cancelled(&self.stopped)?;
        self.stream
            .set_read_timeout(Some(Duration::from_millis(200)))
            .map_err(|_| "AirPlay event timeout unavailable")?;
        if self.buffered.is_empty() {
            match self.stream.peek(&mut [0]) {
                Ok(0) => return Err("AirPlay event connection closed".into()),
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock
                            | std::io::ErrorKind::TimedOut
                            | std::io::ErrorKind::Interrupted
                    ) =>
                {
                    return Ok(None);
                }
                Err(_) => return Err("AirPlay event connection failed".into()),
                Ok(_) => {}
            }
        }
        let deadline = Instant::now() + TIMEOUT;
        let event = self.message(deadline)?;
        let parts: Vec<_> = event.first.split_whitespace().collect();
        if parts.len() != 3 || !["HTTP/1.1", "RTSP/1.0"].contains(&parts[2]) {
            return Err("invalid AirPlay event request".into());
        }
        let mut reply = format!(
            "{} 200 OK\r\nContent-Length: 0\r\nAudio-Latency: 0\r\n",
            parts[2]
        );
        if let Some(sequence) = event.headers.get("cseq") {
            let sequence = sequence
                .parse::<u32>()
                .map_err(|_| "invalid AirPlay event sequence")?;
            reply.push_str(&format!("CSeq: {sequence}\r\n"));
        }
        reply.push_str("\r\n");
        self.write(reply.as_bytes(), deadline)?;
        Ok(Some(event.body))
    }
}

fn refusal(method: &str, path: &str, status: u16) -> String {
    // Report only recognized operation names, never a private RTSP/HLS target or response body.
    let operation = match path.split('?').next().unwrap_or("") {
        name @ ("/command" | "/info" | "/play" | "/stop" | "/rate" | "/feedback"
        | "/playback-info" | "/pair-setup" | "/pair-verify" | "/pair-pin-start") => {
            format!("{method} {name}")
        }
        _ => method.to_owned(),
    };
    format!("AirPlay receiver refused {operation} (status {status})")
}

pub(super) fn plist(bytes: &[u8]) -> Result<plist::Value, String> {
    if bytes.len() > BODY {
        return Err("AirPlay property list exceeds the limit".into());
    }
    if bytes.starts_with(b"bplist00") {
        let trailer = bytes
            .get(bytes.len().saturating_sub(32)..)
            .ok_or("truncated AirPlay property list")?;
        let count = trailer
            .get(8..16)
            .and_then(|b| b.try_into().ok())
            .map(u64::from_be_bytes)
            .ok_or("invalid AirPlay property list")?;
        if count > 4096 {
            return Err("AirPlay property-list object budget exceeded".into());
        }
    }
    let mut events = Vec::new();
    let mut depth = 0usize;
    for event in plist::stream::Reader::new(std::io::Cursor::new(bytes)) {
        let event = event.map_err(|_| "invalid AirPlay property list")?;
        match &event {
            plist::stream::Event::StartArray(length)
            | plist::stream::Event::StartDictionary(length) => {
                if length.is_some_and(|n| n > 1024) {
                    return Err("AirPlay property-list collection budget exceeded".into());
                }
                depth += 1;
                if depth > 16 {
                    return Err("AirPlay property-list nesting budget exceeded".into());
                }
            }
            plist::stream::Event::EndCollection => {
                depth = depth
                    .checked_sub(1)
                    .ok_or("invalid AirPlay property-list nesting")?
            }
            _ => {}
        }
        if events.len() >= 4096 {
            return Err("AirPlay property-list event budget exceeded".into());
        }
        events.push(Ok(event));
    }
    plist::Value::from_events(events).map_err(|_| "invalid AirPlay property list".into())
}
pub(super) fn encode(value: &plist::Value) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    value
        .to_writer_binary(&mut bytes)
        .map_err(|_| "AirPlay property-list encoding failed")?;
    if bytes.len() > BODY {
        return Err("AirPlay property list exceeds the limit".into());
    }
    Ok(bytes)
}

#[cfg(test)]
#[path = "wire_tests.rs"]
mod tests;
