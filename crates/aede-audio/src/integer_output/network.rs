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
    failed: bool,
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
            failed: false,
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
        let result = (|| {
            if self.failed || self.sealed || self.pending() {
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
        let result = (|| {
            if self.failed || self.sealed || self.pending() {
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
        let result = (|| {
            if self.failed {
                return Err("integer visit has failed".into());
            }
            current()?;
            self.pump()?;
            let mut state = self.output.poll_admitted(current)?;
            state.completed &= self.sealed && self.receiver.verified();
            Ok(state)
        })();
        self.check_result(result)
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
        !self.failed && self.receiver.verified()
    }
    pub fn snapshot(&self) -> Snapshot {
        let mut s = self.output.snapshot();
        s.completed &= self.sealed && self.received_verified();
        s
    }
    pub fn pause(&self, paused: bool) {
        self.output.pause(paused);
    }
    pub fn close(&mut self) -> Result<(), String> {
        self.output.close()
    }
    fn check_result<T>(&mut self, result: Result<T, String>) -> Result<T, String> {
        match result {
            Ok(value) => Ok(value),
            Err(error) => {
                self.failed = true;
                match self.output.close() {
                    Ok(()) => Err(error),
                    Err(cleanup) if cleanup == error => Err(error),
                    Err(cleanup) => Err(format!("{error}; {cleanup}")),
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "network_tests.rs"]
mod tests;
