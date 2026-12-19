//! One authenticated integer epoch, one pending bounded packet and one native visit.
use super::{Settings, Snapshot, StreamOutput};
use crate::integer_transport::{Context, Receiver};
use serde_json::Value;
/// Host adapters supply only authenticated socket/control events. Parsing,
/// sample validation, integrity, buffering and native output stay in the SDK.
pub struct NetworkOutput {
    receiver: Receiver,
    output: StreamOutput,
    pending: Vec<i32>,
    offset: usize,
    sealed: bool,
    failure: Option<String>,
}
impl NetworkOutput {
    pub fn open(context: Context, device: &str, settings: Settings) -> Result<Self, String> {
        let output = StreamOutput::open(context.format(), device, settings)?;
        Self::with_output(context, output)
    }
    fn with_output(context: Context, output: StreamOutput) -> Result<Self, String> {
        Ok(Self {
            receiver: Receiver::new(context)?,
            output,
            pending: Vec::new(),
            offset: 0,
            sealed: false,
            failure: None,
        })
    }
    pub fn context(&self) -> &Context {
        self.receiver.context()
    }
    /// True while one validated packet still needs queue space. Do not read a
    /// subsequent audio message until poll has submitted this packet completely.
    pub fn pending(&self) -> bool {
        self.offset < self.pending.len()
    }
    pub fn receive(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.check_failure()?;
        let result = (|| {
            if self.sealed || self.pending() {
                return Err("integer packet cannot replace pending or sealed data".into());
            }
            self.pending = self.receiver.receive(bytes)?;
            self.offset = 0;
            self.pump()
        })();
        self.check_result(result)
    }
    fn pump(&mut self) -> Result<(), String> {
        if self.pending() {
            self.offset += self.output.write(&self.pending[self.offset..])?;
        }
        Ok(())
    }
    /// Only a complete SDK wire comparison may close the native source queue.
    pub fn finish(&mut self, eof: &Value) -> Result<(), String> {
        self.check_failure()?;
        let result = (|| {
            if self.sealed || self.pending() {
                return Err("integer EOF precedes complete submission".into());
            }
            self.receiver.finish(eof)?;
            if self.output.snapshot().supplied_frames != self.receiver.frames() {
                return Err("integer native source coverage mismatch".into());
            }
            self.output.finish()?;
            self.sealed = true;
            Ok(())
        })();
        self.check_result(result)
    }
    pub fn poll_admitted(
        &mut self,
        current: impl Fn() -> Result<(), String>,
    ) -> Result<Snapshot, String> {
        self.check_failure()?;
        let prepared = current().and_then(|()| self.pump());
        self.check_result(prepared)?;
        // The native poll retires its own output on failure and reports cleanup.
        let mut state = self
            .output
            .poll_admitted(current)
            .map_err(|error| self.remember_failure(error))?;
        state.completed &= self.sealed && self.receiver.verified();
        Ok(state)
    }
    /// Source frames handed to the native callback, independently of received or queued frames.
    pub fn consumed_frames(&self) -> u64 {
        self.output.snapshot().consumed_frames
    }
    /// Source frames safe to ACK for this epoch. Hold its final frame until
    /// wire proof, native drain and restoration succeed, including on seek/stop.
    pub fn acknowledgeable_frames(&self) -> u64 {
        let state = self.snapshot();
        if state.completed {
            state.consumed_frames
        } else {
            state.consumed_frames.saturating_sub(1)
        }
    }
    pub fn received_verified(&self) -> bool {
        self.failure.is_none() && self.receiver.verified()
    }
    pub fn snapshot(&self) -> Snapshot {
        let mut snapshot = self.output.snapshot();
        snapshot.completed &= self.sealed && self.received_verified();
        if let Some(error) = &self.failure {
            snapshot.error = Some(error.clone());
        }
        snapshot
    }
    pub fn pause(&self, paused: bool) {
        self.output.pause(paused);
    }
    pub fn close(&mut self) -> Result<(), String> {
        self.output.close()
    }
    fn check_failure(&self) -> Result<(), String> {
        self.failure
            .as_ref()
            .map_or(Ok(()), |error| Err(error.clone()))
    }
    fn check_result<T>(&mut self, result: Result<T, String>) -> Result<T, String> {
        match result {
            Ok(value) => Ok(value),
            Err(error) => {
                let error = match self.output.close() {
                    Ok(()) => error,
                    Err(cleanup) if cleanup == error => error,
                    Err(cleanup) => format!("{error}; {cleanup}"),
                };
                Err(self.remember_failure(error))
            }
        }
    }
    fn remember_failure(&mut self, error: String) -> String {
        self.pending.clear();
        self.offset = 0;
        self.failure = Some(error.clone());
        error
    }
}

#[cfg(test)]
#[path = "network_tests.rs"]
mod tests;
