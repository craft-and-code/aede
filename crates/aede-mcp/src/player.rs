//! Optional private relay to Phémios; no audio output or account token is opened here.
use rmcp::schemars;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
    path::PathBuf,
    time::{Duration, Instant},
};

#[derive(Clone)]
pub(crate) struct Player {
    file: PathBuf,
    data: PathBuf,
}
#[cfg(test)]
#[path = "player_tests.rs"]
mod tests;
#[derive(Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Action {
    Status,
    Play,
    Pause,
    Resume,
    Next,
    Previous,
    Stop,
}
#[derive(Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    /// Use play with an exact local reference; the remaining actions control the current queue.
    action: Action,
    /// Unqualified Aède release, artist or track reference. Required for play, absent otherwise.
    reference: Option<String>,
    /// Literal album search instead of a reference; playback refuses zero or multiple matches.
    query: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Descriptor {
    version: u32,
    address: SocketAddr,
    token: String,
    catalogue: PathBuf,
}
impl Player {
    pub(crate) fn configured(data: PathBuf) -> Result<Option<Self>, String> {
        std::env::var_os("AEDE_MCP_PHEMIOS")
            .map(|file| {
                let file = PathBuf::from(file);
                if !file.is_absolute() {
                    return Err("AEDE_MCP_PHEMIOS needs an absolute private descriptor path".into());
                }
                Ok(Self { file, data })
            })
            .transpose()
    }
    pub(crate) fn cli(&self, arguments: &[String]) -> Result<(), String> {
        let first = arguments.first().map(String::as_str).unwrap_or("help");
        if first.starts_with('-') && !matches!(first, "--help" | "-h" | "--version" | "-v" | "-V") {
            return Err(
                "In Phémios mode put the CLI command first, followed by its options".into(),
            );
        }
        if first == "play"
            && !arguments
                .iter()
                .any(|arg| matches!(arg.as_str(), "--help" | "-h" | "--list-devices"))
        {
            return Err("Use phemios_control for playback with the integrated engine; a CLI player would create a second independent output".into());
        }
        Ok(())
    }
    pub(crate) fn call(&self, request: Request) -> Result<Value, String> {
        match (&request.action, &request.reference, &request.query) {
            (Action::Play, Some(reference), None)
                if reference.len() <= 8192
                    && !reference.chars().any(char::is_control)
                    && ["release:", "artist:", "track:"].iter().any(|kind| {
                        reference
                            .strip_prefix(kind)
                            .is_some_and(|key| !key.is_empty() && !key.starts_with("@phemios/"))
                    }) => {}
            (Action::Play, None, Some(query))
                if !query.trim().is_empty()
                    && query.len() <= 512
                    && !query.chars().any(char::is_control) => {}
            (Action::Play, _, _) => {
                return Err(
                    "Play requires an exact unqualified local album, artist or track reference"
                        .into(),
                );
            }
            (_, None, None) => {}
            _ => return Err("Only play accepts a reference".into()),
        }
        self.exchange(serde_json::to_value(request).map_err(|_| "Invalid player request")?)
    }
    pub(crate) fn application(
        &self,
        command: aede_mcp::application::Command,
    ) -> Result<Value, String> {
        command.validate()?;
        self.exchange(json!({"action":"application","command":command}))
    }
    fn exchange(&self, request: Value) -> Result<Value, String> {
        let metadata = fs::symlink_metadata(&self.file).map_err(|_| "Phémios player relay unavailable; start a matching Phémios build and sign into its local account")?;
        if !metadata.is_file() || metadata.len() > 16_384 {
            return Err("Invalid Phémios descriptor".into());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if metadata.permissions().mode() & 0o077 != 0 {
                return Err("Phémios descriptor must be private".into());
            }
        }
        let mut bytes = Vec::new();
        fs::File::open(&self.file)
            .map_err(|_| "Phémios descriptor unavailable")?
            .take(16_385)
            .read_to_end(&mut bytes)
            .map_err(|_| "Phémios descriptor unavailable")?;
        if bytes.len() > 16_384 {
            return Err("Phémios descriptor exceeds its limit".into());
        }
        let descriptor: Descriptor =
            serde_json::from_slice(&bytes).map_err(|_| "Invalid Phémios descriptor")?;
        if descriptor.version != 1
            || !descriptor.address.ip().is_loopback()
            || descriptor.address.port() == 0
            || descriptor.token.len() != 64
            || !descriptor
                .token
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit())
            || fs::canonicalize(&descriptor.catalogue)
                .map_err(|_| "Phémios catalogue unavailable")?
                != fs::canonicalize(&self.data).map_err(|_| "Configured catalogue unavailable")?
        {
            return Err("Phémios descriptor does not match this local catalogue".into());
        }
        let mut socket = TcpStream::connect_timeout(&descriptor.address, Duration::from_secs(1))
            .map_err(|_| "Phémios player is not running")?;
        socket
            .set_read_timeout(Some(Duration::from_secs(25)))
            .map_err(|_| "Player transport unavailable")?;
        socket
            .set_write_timeout(Some(Duration::from_secs(3)))
            .map_err(|_| "Player transport unavailable")?;
        let envelope = json!({"token":descriptor.token,"request":request}).to_string();
        if envelope.len() + 1 > 16_384 {
            return Err("Player command exceeds its frame".into());
        }
        writeln!(socket, "{envelope}").map_err(|_| "Player request could not be delivered")?;
        let deadline = Instant::now() + Duration::from_secs(25);
        let mut bytes = Vec::new();
        loop {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .ok_or("Player acknowledgement timed out; inspect status before retrying")?;
            socket
                .set_read_timeout(Some(remaining))
                .map_err(|_| "Player transport unavailable")?;
            let mut chunk = [0; 1024];
            let capacity = chunk.len().min(32_769 - bytes.len());
            let count = socket.read(&mut chunk[..capacity]).map_err(
                |_| "Player acknowledgement unavailable; inspect status before retrying",
            )?;
            if count == 0 {
                return Err("Incomplete player acknowledgement".into());
            }
            bytes.extend_from_slice(&chunk[..count]);
            if let Some(end) = bytes.iter().position(|byte| *byte == b'\n') {
                if end + 1 > 32_768 {
                    return Err("Player acknowledgement exceeds its limit".into());
                }
                bytes.truncate(end + 1);
                break;
            }
            if bytes.len() > 32_768 {
                return Err("Player acknowledgement exceeds its limit".into());
            }
        }
        let line = String::from_utf8(bytes).map_err(|_| "Invalid player acknowledgement")?;
        let response: Value =
            serde_json::from_str(&line).map_err(|_| "Invalid player acknowledgement")?;
        if response["ok"] == true {
            response
                .get("result")
                .cloned()
                .ok_or_else(|| "Player result unavailable".into())
        } else {
            Err(response["error"]
                .as_str()
                .unwrap_or("Phémios refused the command")
                .chars()
                .take(2048)
                .collect())
        }
    }
}
