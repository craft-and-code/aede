//! Explicit protocol options preserve the legacy UPnP request contract.
use serde::Deserialize;
use std::net::Ipv4Addr;
#[derive(Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Protocol {
    #[default]
    Upnp,
    Openhome,
    Googlecast,
    Slimproto,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Playback {
    pub bind: Ipv4Addr,
    pub device: String,
    pub tracks: Vec<String>,
    #[serde(default)]
    protocol: Protocol,
    #[serde(default)]
    replace: bool,
    certificate_sha256: Option<String>,
    processing: Option<Processing>,
    #[serde(default, deserialize_with = "super::playback_profile_input::optional")]
    dsp: Option<serde_json::Value>,
}
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Processing {
    Dsp,
    Original,
}
impl Playback {
    pub(super) fn processing(
        &self,
    ) -> Result<Option<aede_core::playback::network::PlaybackProfile>, String> {
        use aede_core::playback::network::PlaybackProfile;
        match (&self.processing, &self.dsp) {
            (Some(Processing::Original), Some(_)) => {
                Err("original output cannot apply a DSP profile".into())
            }
            (_, Some(value)) => {
                if value.to_string().len() > aede_audio::playback::MAX_PROFILE_BYTES {
                    return Err("network DSP profile exceeds its byte budget".into());
                }
                PlaybackProfile::parse(value).map(Some)
            }
            (Some(Processing::Dsp), None) => Ok(Some(PlaybackProfile::neutral())),
            _ => Ok(None),
        }
    }
    pub(super) fn options(&self) -> Result<aede_devices::CastOptions, String> {
        let options = aede_devices::CastOptions {
            bind: self.bind,
            device: self.device.clone(),
            protocol: match self.protocol {
                Protocol::Upnp => aede_devices::DeviceProtocol::Upnp,
                Protocol::Openhome => aede_devices::DeviceProtocol::Openhome,
                Protocol::Googlecast => aede_devices::DeviceProtocol::Googlecast,
                Protocol::Slimproto => aede_devices::DeviceProtocol::Slimproto,
            },
            replace: self.replace,
            certificate_sha256: self.certificate_sha256.clone(),
            port: None,
            volume: None,
        };
        options.validate()?;
        Ok(options)
    }
}
#[cfg(test)]
#[path = "network_audio_profile_tests.rs"]
mod tests;
