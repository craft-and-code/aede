//! One worker-bound mailbox: admission closes atomically when finalization starts.
use crate::dsp::effects::Profile;
pub(super) struct FilterUpdates {
    channels: usize,
    pending: Option<Profile>,
    closed: bool,
}
impl Default for FilterUpdates {
    fn default() -> Self {
        Self::new(2)
    }
}
impl FilterUpdates {
    pub fn new(channels: usize) -> Self {
        Self {
            channels,
            pending: None,
            closed: false,
        }
    }
    pub fn submit(&mut self, profile: Profile) -> Result<bool, String> {
        if self.closed {
            return Ok(false);
        }
        crate::playback::validate_output_filters(self.channels, &profile)?;
        self.pending = Some(profile);
        Ok(true)
    }
    pub fn take(&mut self, last: bool) -> Option<Profile> {
        self.closed |= last;
        self.pending.take()
    }
}
#[cfg(test)]
#[path = "filter_updates_tests.rs"]
mod tests;
