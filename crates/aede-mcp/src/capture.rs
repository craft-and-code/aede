//! Continuously drain owned pipes so verbose CLI work cannot deadlock on a full OS buffer.
use serde_json::{Value, json};
use std::{
    io::Read,
    sync::{Arc, Mutex},
};
const LIMIT: usize = 256 * 1024;
#[derive(Default)]
pub(crate) struct Output {
    bytes: Vec<u8>,
    total: u64,
    done: bool,
    error: Option<String>,
}
impl Output {
    fn append(&mut self, bytes: &[u8]) {
        self.total = self.total.saturating_add(bytes.len() as u64);
        self.bytes.extend_from_slice(bytes);
        if self.bytes.len() > LIMIT {
            self.bytes.drain(..self.bytes.len() - LIMIT);
        }
    }
    pub(crate) fn complete(&self) -> bool {
        self.done
    }
    pub(crate) fn snapshot(&self) -> Value {
        json!({"text":String::from_utf8_lossy(&self.bytes),"bytes":self.total,
            "truncated":self.total > self.bytes.len() as u64,"complete":self.done,
            "lossy_utf8":std::str::from_utf8(&self.bytes).is_err(),"error":self.error})
    }
}
pub(crate) type Pipe = Arc<Mutex<Output>>;
pub(crate) fn drain(mut reader: impl Read + Send + 'static) -> Result<Pipe, String> {
    let pipe = Arc::new(Mutex::new(Output::default()));
    let held = pipe.clone();
    std::thread::Builder::new()
        .name("aede-mcp-output".into())
        .spawn(move || {
            let mut buffer = [0; 8192];
            loop {
                let result = reader.read(&mut buffer);
                if result
                    .as_ref()
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::Interrupted)
                {
                    continue;
                }
                let Ok(mut output) = held.lock() else { return };
                match result {
                    Ok(0) => {
                        output.done = true;
                        return;
                    }
                    Ok(size) => output.append(&buffer[..size]),
                    Err(_) => {
                        output.error = Some("Could not finish reading CLI output".into());
                        output.done = true;
                        return;
                    }
                }
            }
        })
        .map_err(|_| "Could not start CLI output reader")?;
    Ok(pipe)
}
#[cfg(test)]
#[path = "capture_tests.rs"]
mod tests;
