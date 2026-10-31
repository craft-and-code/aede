//! Software bridge from verified wire framing to the shared exact representation session.
use super::{Context, Receiver};
use crate::{
    exact_output::{ExactOutputFormat, MAX_EXACT_BLOCK_FRAMES},
    exact_session::{ExactPcmSession, ExactSessionBlock},
};
use serde_json::Value;
/// Decode, validate and encode received integers once, outside a device callback.
///
/// This owns no socket/device. A successful emit means accepted by the caller,
/// not consumed by hardware. Any failed emission poisons this transfer; restart
/// with a new source epoch rather than retrying a partially submitted packet.
pub struct ExactReceiver {
    receiver: Receiver,
    session: ExactPcmSession,
    submitted: u64,
    failed: bool,
    complete: bool,
}
impl ExactReceiver {
    /// Admit an explicit output representation; caller-supplied precision is not device proof.
    pub fn new(context: Context, output: ExactOutputFormat, token: usize) -> Result<Self, String> {
        let mut session =
            ExactPcmSession::new(context.format(), output).map_err(|e| e.to_string())?;
        session.begin_track(token).map_err(|e| e.to_string())?;
        Ok(Self {
            receiver: Receiver::new(context)?,
            session,
            submitted: 0,
            failed: false,
            complete: false,
        })
    }
    /// Complete source frames accepted by emit, independently of device consumption.
    pub fn submitted_frames(&self) -> u64 {
        self.submitted
    }
    fn open(&self) -> Result<(), String> {
        if self.failed || self.complete {
            Err("Exact integer transfer is terminal.".into())
        } else {
            Ok(())
        }
    }
    /// Validate one whole packet, then emit bounded blocks using the shared adapter.
    pub fn receive(
        &mut self,
        bytes: &[u8],
        mut emit: impl FnMut(ExactSessionBlock<'_>) -> Result<(), String>,
    ) -> Result<(), String> {
        let result = (|| {
            self.open()?;
            let samples = self.receiver.receive(bytes)?;
            let channels = usize::from(self.receiver.context().format().channels());
            for chunk in samples.chunks(MAX_EXACT_BLOCK_FRAMES * channels) {
                let submitted = self
                    .submitted
                    .checked_add((chunk.len() / channels) as u64)
                    .ok_or("Exact integer frame count overflow.")?;
                let block = self.session.push_source(chunk).map_err(|e| e.to_string())?;
                emit(block)?;
                self.submitted = submitted;
            }
            Ok(())
        })();
        if result.is_err() {
            self.failed = true;
        }
        result
    }
    /// Emit completion only after complete wire EOF verification. No padding or tail is added.
    pub fn finish(
        &mut self,
        envelope: &Value,
        mut emit: impl FnMut(ExactSessionBlock<'_>) -> Result<(), String>,
    ) -> Result<(), String> {
        let result = (|| {
            self.open()?;
            self.receiver.finish(envelope)?;
            if self.submitted != self.receiver.frames() {
                return Err("Exact integer submission coverage mismatch.".into());
            }
            emit(self.session.end_track().map_err(|e| e.to_string())?)?;
            self.session.finish().map_err(|e| e.to_string())?;
            self.complete = true;
            Ok(())
        })();
        if result.is_err() {
            self.failed = true;
        }
        result
    }
    /// Complete received/encoded transfer only; no native output or acoustic guarantee.
    pub fn verified(&self) -> bool {
        self.complete && !self.failed && self.receiver.verified()
    }
}
#[cfg(test)]
#[path = "exact_tests.rs"]
mod tests;
