//! Explicit native backend selection; no float or platform fallback.
use crate::{format::IntegerPcmFormat, native_output::driver::FactoryFor};
#[cfg(target_os = "macos")]
use std::sync::Arc;
pub(super) fn factory(
    device: &str,
    reserve: usize,
) -> Result<FactoryFor<IntegerPcmFormat, i32>, String> {
    #[cfg(target_os = "macos")]
    {
        let id = device
            .strip_prefix("coreaudio:")
            .filter(|s| {
                !s.is_empty()
                    && s.len() <= 4096
                    && s.trim() == *s
                    && !s.chars().any(char::is_control)
            })
            .ok_or("integer output needs an explicit CoreAudio device ID")?
            .to_owned();
        Ok(Arc::new(move |format, input, signals| {
            crate::native_output::coreaudio::Session::open_pcm(&id, format, input, signals, reserve)
                .map(|v| Box::new(v) as Box<dyn crate::native_output::driver::Driver>)
        }))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (device, reserve);
        Err("shared native integer output is not yet admitted on this platform".into())
    }
}
/// Device listing is read-only and does not imply strict admission.
pub fn devices() -> Result<Vec<(String, String)>, String> {
    #[cfg(target_os = "macos")]
    {
        Ok(crate::native_output::coreaudio::inventory()?
            .into_iter()
            .map(|(id, name)| (format!("coreaudio:{id}"), name))
            .collect())
    }
    #[cfg(not(target_os = "macos"))]
    {
        Ok(Vec::new())
    }
}
