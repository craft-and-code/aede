//! WASAPI endpoint gain is shared by applications; COM stays on one owned control thread.
use super::Level;
use ::windows::{
    Win32::{
        Media::Audio::{Endpoints::IAudioEndpointVolume, IMMDeviceEnumerator, MMDeviceEnumerator},
        System::Com::*,
    },
    core::PCWSTR,
};
fn error(value: impl std::fmt::Display) -> String {
    format!("Endpoint volume: {value}")
}
struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: balanced with this thread's successful CoInitializeEx.
        unsafe { CoUninitialize() };
    }
}
pub(super) fn access(device: &str, scalar: Option<f32>) -> Result<Option<Level>, String> {
    let id = device
        .strip_prefix("wasapi:")
        .ok_or("Unsupported WASAPI output identity.")?
        .to_owned();
    std::thread::Builder::new()
        .name("aede-endpoint-volume".into())
        .spawn(move || {
            // SAFETY: this newly owned thread has no COM apartment or interfaces.
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
                .ok()
                .map_err(error)?;
            let _apartment = Apartment;
            let encoded: Vec<u16> = id.encode_utf16().chain(Some(0)).collect();
            // SAFETY: all interfaces and the terminated identifier remain on this thread.
            unsafe {
                let enumerator: IMMDeviceEnumerator =
                    CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(error)?;
                let endpoint = enumerator
                    .GetDevice(PCWSTR(encoded.as_ptr()))
                    .map_err(error)?;
                let volume: IAudioEndpointVolume =
                    endpoint.Activate(CLSCTX_ALL, None).map_err(error)?;
                if let Some(value) = scalar {
                    volume
                        .SetMasterVolumeLevelScalar(value, std::ptr::null())
                        .map_err(error)?;
                }
                let scalar = volume.GetMasterVolumeLevelScalar().map_err(error)?;
                let db = volume.GetMasterVolumeLevel().map_err(error)?;
                Ok(Some(Level {
                    scalar,
                    decibels: db.is_finite().then_some(db),
                }))
            }
        })
        .map_err(error)?
        .join()
        .map_err(|_| "Endpoint volume worker failed.".to_owned())?
}
