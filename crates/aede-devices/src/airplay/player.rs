//! URL-only AirPlay 2 sender; the caller keeps its original DSP/ALAC/HLS format decisions.
use super::{
    Credentials,
    channels::Channels,
    crypto, pairing,
    wire::{self, Wire},
};
use std::{
    net::Ipv4Addr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
const PLIST: &[(&str, &str)] = &[
    ("Content-Type", "application/x-apple-binary-plist"),
    ("X-Apple-ProtocolVersion", "1"),
    ("X-Apple-Stream-ID", "1"),
];
/// Bounded diagnostics, without control secrets, private URLs or media bytes.
#[derive(Default, Debug, serde::Serialize)]
pub struct LiveReport {
    /// Selected URL-control profile, without receiver identity or media location.
    pub profile: Option<&'static str>,
    /// Receiver media readiness was actually observed.
    pub started: bool,
    /// Time until that observation, not acoustic output latency.
    pub started_after_ms: Option<u64>,
    /// Number of legacy state reads or authenticated playback-state events.
    pub status_reads: u64,
    /// Owned Stop/teardown received a successful protocol reply.
    pub stop_confirmed: bool,
}
pub(super) fn dictionary(
    fields: impl IntoIterator<Item = (&'static str, plist::Value)>,
) -> plist::Value {
    plist::Value::Dictionary(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}
pub(super) fn text(s: &str) -> plist::Value {
    plist::Value::String(s.into())
}
pub(super) fn integer(n: u64) -> plist::Value {
    plist::Value::Integer(n.into())
}
fn validate_url(bind: Ipv4Addr, url: &str) -> Result<(), String> {
    let uri = url
        .parse::<hyper::Uri>()
        .map_err(|_| "invalid live AirPlay URL")?;
    if url.len() > 2048
        || uri.scheme_str() != Some("http")
        || uri.host().and_then(|h| h.parse::<Ipv4Addr>().ok()) != Some(bind)
        || !uri.port_u16().is_some_and(|p| p > 0)
        || uri.query().is_some()
        || !uri.path().ends_with("/index.m3u8")
        || url.contains(['\r', '\n', '#', '@'])
    {
        return Err("AirPlay requires the caller's local HTTP HLS presentation URL".into());
    }
    Ok(())
}
fn status(wire: &mut Wire) -> Result<plist::Value, String> {
    let bytes = wire.checked("GET", "/playback-info", &[], &[])?;
    if bytes.is_empty() {
        return Ok(dictionary([]));
    }
    wire::plist(&bytes)
}
fn playing(value: &plist::Value) -> Result<bool, String> {
    let info = value
        .as_dictionary()
        .ok_or("invalid AirPlay playback state")?;
    if let Some(error) = info.get("error") {
        let code = error
            .as_dictionary()
            .and_then(|e| e.get("code"))
            .and_then(plist::Value::as_signed_integer);
        return Err(code.map_or_else(
            || "AirPlay receiver reported a media error".into(),
            |c| format!("AirPlay receiver reported a media error ({c})"),
        ));
    }
    let rate = info
        .get("rate")
        .and_then(|v| {
            v.as_real()
                .or_else(|| v.as_signed_integer().map(|n| n as f64))
        })
        .unwrap_or(0.0);
    Ok(rate.is_finite()
        && rate > 0.0
        && info.get("readyToPlay").and_then(plist::Value::as_boolean) == Some(true))
}
/// Play one caller-owned HLS URL over an authenticated AirPlay 2 control/event session.
/// Cancellation tears down only this connection/session; it never opens a successor to stop it.
pub fn play_hls(
    bind: Ipv4Addr,
    endpoint: &str,
    url: &str,
    credentials: &Credentials,
    cancelled: Arc<AtomicBool>,
    started: Arc<AtomicBool>,
    report: &mut LiveReport,
) -> Result<(), String> {
    *report = LiveReport::default();
    super::super::validate_ip(bind)?;
    let peer = super::endpoint(endpoint)?;
    validate_url(bind, url)?;
    super::cancelled(&cancelled)?;
    let mut wire = Wire::connect(bind, endpoint, cancelled.clone())?;
    let mut secret = pairing::verify(&mut wire, credentials)?;
    let uuid = crypto::identifier()?.to_ascii_uppercase();
    wire.session(&uuid)?;
    let target = format!("rtsp://{bind}/{}", u32::from_be_bytes(crypto::random()?));
    let mut channels = Channels::start(bind, *peer.ip())?;
    let mut address = crypto::random::<6>()?;
    address[0] = (address[0] | 2) & 0xfe; // Private session identity, never the host hardware address.
    let address = address
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":");
    let setup = dictionary([
        ("deviceID", text(&address)),
        ("macAddress", text(&address)),
        ("sessionUUID", text(&uuid)),
        (
            "sessionCorrelationUUID",
            text(&crypto::identifier()?.to_ascii_uppercase()),
        ),
        ("timingPort", integer(u64::from(channels.port))),
        ("timingProtocol", text("NTP")),
        ("isMultiSelectAirPlay", plist::Value::Boolean(true)),
        ("groupContainsGroupLeader", plist::Value::Boolean(false)),
        ("name", text("Phemios")),
        ("model", text("iPhone14,3")),
        ("osName", text("iPhone OS")),
        ("osVersion", text("16.5")),
        ("osBuildVersion", text("20F66")),
        ("sourceVersion", text("690.7.1")),
        ("senderSupportsRelay", plist::Value::Boolean(false)),
        ("statsCollectionEnabled", plist::Value::Boolean(false)),
    ]);
    let mut owned = false;
    let mut queue = None;
    let mut result = (|| {
        let response =
            wire::plist(&wire.checked("SETUP", &target, PLIST, &wire::encode(&setup)?)?)?;
        let port = response
            .as_dictionary()
            .and_then(|d| d.get("eventPort"))
            .and_then(plist::Value::as_unsigned_integer)
            .and_then(|v| u16::try_from(v).ok())
            .filter(|p| *p > 0)
            .ok_or("AirPlay receiver omitted its authenticated event channel")?;
        channels.events(bind, *peer.ip(), port, &secret, cancelled.clone())?;
        secret.fill(0);
        let info = wire::plist(&wire.checked_rtsp("GET", "/info", &[], &[])?)?;
        wire.checked("RECORD", &target, &[], &[])?;
        if super::queue::supported(&info) {
            report.profile = Some("unified_media_control");
            queue = Some(super::queue::Queue::prepare(&mut wire, &target, &address)?);
            owned = true;
            if let Some(queue) = &queue {
                queue.load(&mut wire, url)?;
            }
        } else {
            report.profile = Some("legacy_url");
            let body = dictionary([
                ("Content-Location", text(url)),
                ("Start-Position-Seconds", plist::Value::Real(0.0)),
                ("uuid", text(&uuid)),
                ("streamType", integer(1)),
                ("mediaType", text("file")),
                ("rate", plist::Value::Real(1.0)),
                ("volume", plist::Value::Real(1.0)),
                ("clientBundleID", text("fr.craftandcode.phemios")),
                ("clientProcName", text("Phemios")),
                ("SenderMACAddress", text(&address)),
                ("model", text("iPhone14,3")),
                ("osBuildVersion", text("20F66")),
            ]);
            wire.checked("POST", "/play", PLIST, &wire::encode(&body)?)?;
            owned = true;
            // /play loads an item paused on current AirPlay 2 receivers; explicit rate starts it.
            wire.checked_rtsp("POST", "/rate?value=1.000000", &[], &[])?;
        }
        let began = Instant::now();
        let mut feedback = Instant::now();
        let mut feedback_supported = true;
        loop {
            if cancelled.load(Ordering::Acquire) {
                break Ok(());
            }
            channels.check()?;
            let events = channels.playback()?;
            let value = if queue.is_some() {
                report.status_reads = events.reads;
                dictionary([
                    (
                        "rate",
                        plist::Value::Real(if events.started { 1.0 } else { 0.0 }),
                    ),
                    ("readyToPlay", events.started.into()),
                ])
            } else {
                report.status_reads = report.status_reads.saturating_add(1);
                status(&mut wire)?
            };
            if cancelled.load(Ordering::Acquire) {
                break Ok(());
            }
            if queue.is_some() && events.ended {
                owned = false;
                break Ok(());
            }
            if playing(&value)? {
                if !report.started {
                    report.started = true;
                    report.started_after_ms =
                        Some(began.elapsed().as_millis().min(u128::from(u64::MAX)) as u64);
                    started.store(true, Ordering::Release);
                }
            } else if !report.started && began.elapsed() > Duration::from_secs(30) {
                return Err(
                    "AirPlay receiver did not confirm media readiness within 30 seconds".into(),
                );
            } else if queue.is_none()
                && report.started
                && value.as_dictionary().is_some_and(|d| {
                    d.is_empty()
                        // An item can become unready while it is rebuffering. The
                        // URL profile's duration still identifies the loaded media.
                        || (!d.contains_key("duration")
                            && d.get("readyToPlay").and_then(plist::Value::as_boolean)
                                == Some(false))
                })
            {
                owned = false;
                break Ok(());
            }
            if feedback_supported && feedback.elapsed() >= Duration::from_secs(2) {
                feedback_supported = wire.feedback()?;
                feedback = Instant::now();
            }
            for _ in 0..5 {
                if cancelled.load(Ordering::Acquire) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    })();
    secret.fill(0);
    if cancelled.load(Ordering::Acquire)
        && result.as_ref().err().is_some_and(|e| e == super::CANCELLED)
    {
        result = Ok(());
    }
    wire.begin_cleanup();
    let stop = if owned {
        if let Some(queue) = &queue {
            queue.stop(&mut wire)
        } else {
            wire.checked("POST", "/stop", &[], &[]).map(|_| ())
        }
    } else {
        Ok(())
    };
    // Even a refused Stop must not prevent teardown of our authenticated session.
    let teardown = wire.checked("TEARDOWN", &target, &[], &[]).map(|_| ());
    let cleanup = stop.and(teardown);
    report.stop_confirmed = cleanup.is_ok();
    drop(channels);
    match (result, cleanup) {
        (Err(error), Err(_)) => Err(format!("{error}; owned AirPlay teardown was not confirmed")),
        (Err(error), _) => Err(error),
        (_, Err(error)) => Err(format!("owned AirPlay teardown was not confirmed: {error}")),
        _ => Ok(()),
    }
}

#[cfg(test)]
#[path = "player_tests.rs"]
mod tests;
