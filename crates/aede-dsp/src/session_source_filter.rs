//! Preserve source-EQ history through compatible natural visits, before conversion/gain.
use super::*;
impl PcmSession {
    /// Validate an optional source filter before mutating or draining a continuous session.
    pub fn validate_source_filter(
        input: PcmFormat,
        profile: Option<&crate::multichannel::Profile>,
    ) -> Result<(), SessionError> {
        if let Some(profile) = profile {
            // Both conventional mono masks address the same single source
            // channel. A canonical mono correction does not change its position.
            let mono = matches!(input.layout().mask(), Some(0x1 | 0x4))
                && profile.layout == crate::ChannelLayout::MONO;
            if !profile.enabled
                || (input.layout().mask().is_some() && profile.layout != input.layout() && !mono)
                || profile.channels.len() != usize::from(input.channels())
                || profile
                    .channels
                    .iter()
                    .any(|c| c.impulse.is_some() || c.delay_ms != 0.)
                || profile.matrix.iter().enumerate().any(|(i, row)| {
                    row.iter()
                        .enumerate()
                        .any(|(j, value)| *value != if i == j { 1. } else { 0. })
                })
            {
                return Err(SessionError::SourceFilter(
                    crate::effects::Error::InvalidProfile,
                ));
            }
            profile
                .validate(input.sample_rate())
                .map_err(SessionError::SourceFilter)?;
        }
        Ok(())
    }

    /// Install a bounded source filter between visits. Identical controls retain their IIR state.
    /// Filtered submissions are bounded to 4096 frames. No FIR/delay/tail is admitted here.
    pub fn set_source_filter(
        &mut self,
        profile: Option<crate::multichannel::Profile>,
    ) -> Result<(), SessionError> {
        if self.finished {
            return Err(SessionError::Finished);
        }
        if self.active {
            return Err(SessionError::TrackActive);
        }
        Self::validate_source_filter(self.input, profile.as_ref())?;
        if self.source_filter.as_ref().map(|(p, _)| p) == profile.as_ref() {
            return Ok(());
        }
        let next = profile
            .map(|profile| {
                let processor = crate::multichannel::Processor::new(
                    self.input.sample_rate(),
                    profile.layout,
                    profile.clone(),
                )
                .map_err(SessionError::SourceFilter)?;
                Ok::<_, SessionError>((profile, processor))
            })
            .transpose()?;
        self.source_filter = next;
        Ok(())
    }
}
#[cfg(test)]
#[path = "session_source_filter_tests.rs"]
mod tests;
