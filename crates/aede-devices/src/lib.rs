//! Explicit, finite LAN playback on SlimProto, UPnP AV, OpenHome and Cast devices.
//!
//! This controller is separate from the authenticated catalog API. A local
//! caller selects up to 64 files and exactly one private IPv4 device.
//! The temporary media listener exposes only that selection, with a random
//! session capability and a matching peer address. No transfer creates listening
//! history. Explicit DSP APIs first prepare shared float64/PCM24 renditions;
//! original APIs remain unchanged. Physical compatibility needs real acceptance.
//!
//! [`discover`] and [`cast`] are blocking, explicit operations. They use their
//! own bounded Tokio runtime; [`cast`] monitors Ctrl-C and reports listener
//! addresses on standard output. This crate has no server API dependency or
//! catalog/account mutation. See the crate README and device guide for LAN
//! restrictions and the initial protocol profiles.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::PathBuf;

use aede_core::tags::AudioProperties;
use tokio::sync::watch;

/// Explicit AirPlay pairing and caller-owned HLS playback, independent of media encoding.
#[cfg(feature = "airplay")]
pub mod airplay;
mod cast_discovery;
mod cast_report;
mod cast_tls;
mod cast_wire;
mod googlecast;
mod media;
/// Shared original-file MIME and HTTP byte-range policy, without API routes.
pub mod original;
mod slimproto;
mod telemetry;
mod upnp;

pub use cast_report::CastLiveReport;
pub use media::SelectedSource;
pub use telemetry::NetworkTelemetry;
pub use upnp::DeviceDescription;

/// The device's control language, independent of the audio file format.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeviceProtocol {
    /// A Squeezebox-compatible player explicitly connects to Aède's TCP port.
    Slimproto,
    /// Aède controls an advertised UPnP AVTransport renderer.
    Upnp,
    /// Aède supplies a finite queue to an OpenHome Playlist renderer.
    Openhome,
    /// Aède supplies original-file URLs to a certificate-pinned Cast receiver.
    Googlecast,
}

/// An original local audio file offered for this one casting session.
#[derive(Clone, Debug)]
pub(crate) struct DeviceTrack {
    pub path: PathBuf,
    pub title: String,
    pub mime: &'static str,
    pub properties: AudioProperties,
}

/// Explicit LAN addresses and queue replacement policy for [`cast`].
#[derive(Clone, Debug)]
pub struct CastOptions {
    /// A specific local private or loopback IPv4 address, never `0.0.0.0`.
    pub bind: Ipv4Addr,
    /// The chosen transport.
    pub protocol: DeviceProtocol,
    /// SlimProto peer IP, Cast `IP[:port]`, or UPnP/OpenHome HTTP description URL.
    pub device: String,
    /// SlimProto listener port; use 3483 normally. Other protocols require None.
    pub port: Option<u16>,
    /// Explicit permission to replace an OpenHome playlist or active Cast session.
    pub replace: bool,
    /// Optional explicit SlimProto linear digital gain percentage, 0 to 100.
    /// None preserves device gain; fresh software players may be muted.
    pub volume: Option<u8>,
    /// Exact trusted receiver leaf-certificate SHA-256, for Google Cast only.
    /// This explicit pin replaces CA/hostname trust; no insecure TLS mode exists.
    pub certificate_sha256: Option<String>,
}

pub(crate) fn validate_ip(ip: Ipv4Addr) -> Result<(), String> {
    if ip.is_unspecified()
        || ip.is_broadcast()
        || !(ip.is_private() || ip.is_loopback() || ip.is_link_local())
    {
        return Err(
            "device playback requires a specific private, link-local or loopback IPv4 address"
                .into(),
        );
    }
    Ok(())
}

impl CastOptions {
    /// Validate every option before opening files or network listeners.
    pub fn validate(&self) -> Result<Ipv4Addr, String> {
        validate_ip(self.bind)?;
        if self.volume.is_some_and(|volume| volume > 100) {
            return Err("--device-volume must be between 0 and 100".into());
        }
        if self.protocol != DeviceProtocol::Googlecast && self.certificate_sha256.is_some() {
            return Err("--device-certificate is only supported by Google Cast".into());
        }
        match self.protocol {
            DeviceProtocol::Slimproto => {
                if self.replace {
                    return Err("--replace is only supported by OpenHome".into());
                }
                if self.port == Some(0) {
                    return Err("the SlimProto listener needs a non-zero port".into());
                }
                let peer = self
                    .device
                    .parse::<Ipv4Addr>()
                    .map_err(|_| "SlimProto --device must be a literal IPv4 address")?;
                validate_ip(peer)?;
                Ok(peer)
            }
            DeviceProtocol::Upnp | DeviceProtocol::Openhome => {
                if self.volume.is_some() {
                    return Err("--device-volume is only supported by SlimProto".into());
                }
                if self.port.is_some() {
                    return Err("--port is only supported by SlimProto".into());
                }
                if self.replace && self.protocol != DeviceProtocol::Openhome {
                    return Err("--replace is only supported by OpenHome".into());
                }
                let peer = upnp::device_ip(&self.device)?;
                validate_ip(peer)?;
                Ok(peer)
            }
            DeviceProtocol::Googlecast => {
                if self.port.is_some() || self.volume.is_some() {
                    return Err("Google Cast uses IP:PORT in --device and preserves volume; --port and --device-volume are SlimProto-only".into());
                }
                cast_tls::parse_pin(self.certificate_sha256.as_deref().ok_or(
                    "Google Cast requires --device-certificate SHA256; inspect it with aede devices --protocol googlecast --bind IP --device IP and verify it on a trusted LAN")?)?;
                Ok(*googlecast::endpoint(&self.device)?.ip())
            }
        }
    }
}

fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|error| format!("cannot start the device controller: {error}"))
}

async fn finish_controller(
    result: Result<(), String>,
    signal_task: tokio::task::JoinHandle<Result<(), String>>,
) -> Result<(), String> {
    signal_task.abort();
    let signal_result = match signal_task.await {
        Ok(result) => result,
        Err(error) if error.is_cancelled() => Ok(()),
        Err(error) => Err(format!("Ctrl-C monitor failed: {error}")),
    };
    match (result, signal_result) {
        (Err(transport), Err(signal)) => Err(format!("{transport}; {signal}")),
        (Err(error), _) | (_, Err(error)) => Err(error),
        (Ok(()), Ok(())) => Ok(()),
    }
}

/// Perform one bounded SSDP discovery on an explicitly selected interface.
///
/// Network activity occurs only during this call. Devices outside the LAN IP
/// policy, cross-host descriptions and unsupported services are not followed.
pub fn discover(bind: Ipv4Addr) -> Result<Vec<DeviceDescription>, String> {
    validate_ip(bind)?;
    runtime()?.block_on(upnp::discover(bind))
}

/// Perform one bounded mDNS discovery of Google Cast endpoints on this interface.
///
/// Discovery is unauthenticated and never grants trust to an advertised device.
/// Complete responses must bind their SRV/A records to the responding LAN IP.
pub fn discover_cast(bind: Ipv4Addr) -> Result<Vec<DeviceDescription>, String> {
    validate_ip(bind)?;
    runtime()?.block_on(cast_discovery::discover(bind))
}

/// Observe a Google Cast endpoint's leaf-certificate SHA-256 without casting.
///
/// The TLS handshake is deliberately rejected before application data. This is
/// an unauthenticated observation, not automatic pairing or manufacturer trust;
/// verify the endpoint on a trusted LAN before using this value as a cast pin.
pub fn inspect_cast_certificate(bind: Ipv4Addr, device: &str) -> Result<String, String> {
    validate_ip(bind)?;
    let peer = googlecast::endpoint(device)?;
    runtime()?.block_on(cast_tls::inspect(bind, *peer.ip(), peer.port()))
}

/// Play a finite selection on exactly one LAN device until completion or Ctrl-C.
///
/// Files are opened read-only and sent unchanged, without normalization or
/// transcoding. Adapters preflight advertised or conservatively allowed formats. This method
/// does not create listening history: transport/device status is not a native
/// PCM consumption acknowledgement. A request to stop is sent on Ctrl-C;
/// a powered-off or disconnected device cannot acknowledge that request.
pub fn cast(options: CastOptions, paths: Vec<PathBuf>) -> Result<(), String> {
    cast_inner(options, || media::prepare(paths), None)
}

/// Play an explicitly selected queue until completion or owner-requested cancellation.
/// The embedding application owns the flag; no process-wide signal handler is installed.
pub fn cast_controlled(
    options: CastOptions,
    paths: Vec<PathBuf>,
    cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Result<(), String> {
    if cancelled.load(std::sync::atomic::Ordering::Acquire) {
        return Err("device playback cancelled before admission".into());
    }
    cast_inner(options, || media::prepare(paths), Some(cancelled))
}

/// Play originals against their already admitted identities until completion or cancellation.
///
/// Unlike path-only selection, preparation retains the identity checked by
/// [`SelectedSource::from_expected`]. A changed source is refused before any
/// media listener or device controller starts. The owner supplies cancellation.
pub fn cast_selected_controlled(
    options: CastOptions,
    sources: Vec<SelectedSource>,
    cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Result<(), String> {
    if cancelled.load(std::sync::atomic::Ordering::Acquire) {
        return Err("device playback cancelled before admission".into());
    }
    cast_inner(
        options,
        || media::prepare_selected(sources),
        Some(cancelled),
    )
}

/// Render through the shared float64 DSP before offering seekable WAVs at the admitted source precision.
/// Original-file and DoP APIs are deliberately separate from this renderer.
pub fn cast_selected_dsp_controlled(
    options: CastOptions,
    sources: Vec<SelectedSource>,
    profile: aede_core::playback::network::PlaybackProfile,
    cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Result<(), String> {
    let flag = cancelled.clone();
    profile.validate()?;
    cast_inner(
        options,
        || media::render_sources(media::prepare_selected_dsp(sources)?, profile, Some(&flag)),
        Some(cancelled),
    )
}

/// CLI-owned DSP casting; the original transport remains available through [`cast`].
pub fn cast_dsp(
    options: CastOptions,
    paths: Vec<PathBuf>,
    profile: aede_core::playback::network::PlaybackProfile,
) -> Result<(), String> {
    options.validate()?;
    profile.validate()?;
    let signals = runtime()?;
    let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let signal_flag = cancelled.clone();
    let monitor = signals.spawn(async move {
        let result = tokio::signal::ctrl_c()
            .await
            .map_err(|e| format!("cannot monitor Ctrl-C: {e}"));
        signal_flag.store(true, std::sync::atomic::Ordering::Release);
        result
    });
    let flag = cancelled.clone();
    let result = cast_inner(
        options,
        || media::render_sources(media::prepare_dsp(paths)?, profile, Some(&flag)),
        Some(cancelled),
    );
    let result = signals.block_on(finish_controller(result, monitor));
    signals.shutdown_timeout(std::time::Duration::from_secs(2));
    result
}

/// Account-owned casting with actual rendition, HTTP delivery and owned protocol evidence.
/// A missing profile keeps the original-file route and never asserts receiver bit-perfectness.
pub fn cast_selected_observed(
    options: CastOptions,
    sources: Vec<SelectedSource>,
    profile: Option<aede_core::playback::network::PlaybackProfile>,
    cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    telemetry: std::sync::Arc<NetworkTelemetry>,
) -> Result<(), String> {
    if let Some(profile) = &profile {
        profile.validate()?;
    }
    let flag = cancelled.clone();
    cast_observed(
        options,
        || match profile {
            Some(profile) => {
                media::render_sources(media::prepare_selected_dsp(sources)?, profile, Some(&flag))
            }
            None => media::prepare_selected(sources),
        },
        Some(cancelled),
        Some(telemetry),
    )
}

fn cast_inner(
    options: CastOptions,
    prepare: impl FnOnce() -> Result<Vec<media::Source>, String>,
    cancelled: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
) -> Result<(), String> {
    cast_observed(options, prepare, cancelled, None)
}
fn cast_observed(
    options: CastOptions,
    prepare: impl FnOnce() -> Result<Vec<media::Source>, String>,
    cancelled: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    telemetry: Option<std::sync::Arc<NetworkTelemetry>>,
) -> Result<(), String> {
    struct Retire(Option<std::sync::Arc<NetworkTelemetry>>);
    impl Drop for Retire {
        fn drop(&mut self) {
            if let Some(t) = &self.0 {
                t.clear();
            }
        }
    }
    let _retire = Retire(telemetry.clone());
    let peer = options.validate()?;
    if cancelled
        .as_ref()
        .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Acquire))
    {
        return Err("device playback cancelled before preparation".into());
    }
    let sources = prepare()?;
    if cancelled
        .as_ref()
        .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Acquire))
    {
        return Err("device playback cancelled before controller admission".into());
    }
    let tracks = sources
        .iter()
        .map(|source| source.track.clone())
        .collect::<Vec<_>>();
    if options.protocol == DeviceProtocol::Googlecast {
        googlecast::preflight(&tracks)?;
    }
    let runtime = runtime()?;
    let result = runtime.block_on(async move {
        let media =
            media::MediaServer::start_observed(options.bind, peer, sources, telemetry.clone())
                .await?;
        let (shutdown, signal) = watch::channel(false);
        let signal_task = tokio::spawn(async move {
            let result = if let Some(cancelled) = cancelled {
                while !cancelled.load(std::sync::atomic::Ordering::Acquire) {
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }
                Ok(())
            } else {
                tokio::signal::ctrl_c()
                    .await
                    .map_err(|error| format!("cannot monitor Ctrl-C: {error}"))
            };
            let _ = shutdown.send(true);
            result
        });
        println!(
            "Device media: {} (selected media only; Ctrl-C stops playback)",
            media.address()
        );
        let result = match options.protocol {
            DeviceProtocol::Slimproto => {
                match tokio::net::TcpListener::bind(SocketAddrV4::new(
                    options.bind,
                    options.port.unwrap_or(3483),
                ))
                .await
                {
                    Ok(listener) => {
                        println!(
                            "SlimProto: {} — connect the selected player to this address",
                            listener.local_addr().map_err(|error| error.to_string())?
                        );
                        slimproto::run_observed(
                            listener,
                            peer,
                            &tracks,
                            media.urls(),
                            options.volume,
                            signal,
                            telemetry.clone(),
                        )
                        .await
                    }
                    Err(error) => Err(format!("cannot open the SlimProto listener: {error}")),
                }
            }
            DeviceProtocol::Googlecast => {
                googlecast::run_observed(
                    options.bind,
                    &options.device,
                    options
                        .certificate_sha256
                        .as_deref()
                        .ok_or("missing Cast certificate pin")?,
                    &tracks,
                    media.urls(),
                    options.replace,
                    signal,
                    telemetry.clone(),
                )
                .await
            }
            protocol => {
                upnp::run_observed(
                    protocol,
                    &options.device,
                    &tracks,
                    media.urls(),
                    options.replace,
                    signal,
                    telemetry.clone(),
                )
                .await
            }
        };
        let result = finish_controller(result, signal_task).await;
        media.stop().await;
        result
    });
    // A stuck OS/filesystem operation must not prevent explicit shutdown.
    runtime.shutdown_timeout(std::time::Duration::from_secs(2));
    result
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "test_support.rs"]
mod test_support;

/// Cast one caller-owned H.264 fragmented-MP4 live HLS presentation with receiver-compatible audio, without opening catalogue files or creating a media server.
/// The URL must be HTTP on the selected local IPv4 interface, with a bounded opaque path.
/// The caller owns source lifetime and cancellation. This is separate from original-file casting.
pub fn cast_hls_controlled(
    options: CastOptions,
    url: String,
    cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    started: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Result<(), String> {
    cast_hls_controlled_with_report(
        options,
        url,
        cancelled,
        started,
        &mut CastLiveReport::default(),
    )
}

/// Cast a live HLS source and populate a fresh, serde-compatible report for this attempt.
pub fn cast_hls_controlled_with_report(
    options: CastOptions,
    url: String,
    cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    started: std::sync::Arc<std::sync::atomic::AtomicBool>,
    report: &mut CastLiveReport,
) -> Result<(), String> {
    *report = CastLiveReport::default();
    options.validate()?;
    let uri = url
        .parse::<hyper::Uri>()
        .map_err(|_| "invalid live HLS URL")?;
    if options.protocol != DeviceProtocol::Googlecast
        || url.len() > 2048
        || uri.scheme_str() != Some("http")
        || uri.host().and_then(|host| host.parse::<Ipv4Addr>().ok()) != Some(options.bind)
        || !uri.port_u16().is_some_and(|port| port > 0)
        || uri.query().is_some()
        || !uri.path().ends_with("/index.m3u8")
        || url.contains(['\r', '\n', '#', '@'])
    {
        return Err("live Cast requires a local HTTP HLS presentation URL".into());
    }
    if cancelled.load(std::sync::atomic::Ordering::Acquire) {
        return Err("device playback cancelled before admission".into());
    }
    let runtime = runtime()?;
    let result = runtime.block_on(async move {
        let (stop, signal) = watch::channel(false);
        let watcher = tokio::spawn(async move {
            while !cancelled.load(std::sync::atomic::Ordering::Acquire) {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            let _ = stop.send(true);
        });
        let result = googlecast::live(&options, &url, signal, &started, report).await;
        watcher.abort();
        result
    });
    runtime.shutdown_timeout(std::time::Duration::from_secs(2));
    result
}
