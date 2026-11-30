//! Minimal Rust AirPlay 2 sender: explicit LAN discovery, PIN pairing and caller-owned HLS.
//! Encoding and DSP remain outside the protocol; no automatic audio-format conversion exists here.
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::{Arc, atomic::AtomicBool};
mod channels;
mod crypto;
mod pairing;
mod player;
mod queue;
mod tlv;
mod wire;
pub use pairing::{Credentials, Pairing};
pub use player::{LiveReport, play_hls};

/// One responding DNS-SD receiver. Advertising an identity does not establish trust.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Receiver {
    /// Stable service instance, independent of the current DHCP address.
    pub identity: String,
    /// Device-supplied display name, never interpreted as an address.
    pub name: String,
    /// Exact private IPv4 control endpoint.
    pub endpoint: String,
}
/// Perform one bounded explicit DNS-SD query, without pairing or starting playback.
pub fn discover(bind: Ipv4Addr) -> Result<Vec<Receiver>, String> {
    let runtime = super::runtime()?;
    let result = runtime.block_on(async {
        Ok(
            super::cast_discovery::discover_service(bind, "_airplay._tcp.local")
                .await?
                .into_iter()
                .map(|a| Receiver {
                    identity: a.identity,
                    name: a.description.name,
                    endpoint: a.description.location,
                })
                .collect(),
        )
    });
    runtime.shutdown_timeout(std::time::Duration::from_secs(2));
    result
}
pub(super) fn endpoint(raw: &str) -> Result<SocketAddrV4, String> {
    let address = raw
        .parse::<SocketAddrV4>()
        .map_err(|_| "invalid AirPlay receiver endpoint")?;
    super::validate_ip(*address.ip())?;
    if address.port() == 0 {
        return Err("invalid AirPlay receiver port".into());
    }
    Ok(address)
}
pub(super) const CANCELLED: &str = "AirPlay operation cancelled";
pub(super) fn cancelled(cancelled: &Arc<AtomicBool>) -> Result<(), String> {
    if cancelled.load(std::sync::atomic::Ordering::Acquire) {
        Err(CANCELLED.into())
    } else {
        Ok(())
    }
}

#[cfg(test)]
#[path = "queue_tests.rs"]
mod queue_tests;
#[cfg(test)]
mod test_support;
#[cfg(test)]
#[path = "protocol_tests.rs"]
mod tests;
