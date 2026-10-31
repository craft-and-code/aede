//! One worker-bound mailbox: admission closes atomically when finalization starts.
use crate::dsp::effects::Profile;
#[derive(Default)]
pub(super) struct FilterUpdates {
    pending: Option<Profile>,
    closed: bool,
}
impl FilterUpdates {
    pub fn submit(&mut self, profile: Profile) -> bool {
        if self.closed {
            return false;
        }
        self.pending = Some(profile);
        true
    }
    pub fn take(&mut self, last: bool) -> Option<Profile> {
        self.closed |= last;
        self.pending.take()
    }
}
#[cfg(test)]
#[path = "filter_updates_tests.rs"]
mod tests;
