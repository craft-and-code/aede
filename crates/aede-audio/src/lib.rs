//! Audio primitives shared by Aède, Phémios and FlacCompagnon.
//!
//! No catalogue, account, network, history or application dependency. Decoding,
//! queueing and device output are explicit features. The minimal player applies
//! volume/format adaptation by default; explicit shared profiles add DSP. Album
//! measurement is separately optional. Exact PCM software contracts are device-independent; native exact output needs separate qualification. A separate explicit DoP output transports original DSD
//! words through exclusive integer backends. Rich applications retain policy.
#[cfg(feature = "dsp")]
pub use aede_dsp as dsp;
#[cfg(feature = "queue")]
pub mod alsa_hw;
#[cfg(feature = "decode")]
pub mod bluray;
#[cfg(feature = "queue")]
mod buffering;
#[cfg(feature = "decode")]
pub mod decode;
#[cfg(feature = "diagnostic-bench")]
pub mod diagnostic_bench;
#[cfg(feature = "decode")]
pub mod dop;
#[cfg(feature = "decode")]
pub mod dsd;
#[cfg(feature = "dsp")]
pub mod exact_output;
#[cfg(feature = "dsp")]
pub mod exact_session;
#[cfg(feature = "dsp")]
pub mod format;
#[cfg(all(feature = "decode", feature = "dsp"))]
pub mod integer;
#[cfg(feature = "integer-transport")]
pub mod integer_transport;
pub mod integrity;
#[cfg(all(feature = "decode", feature = "dsp", feature = "integrity-sha256"))]
pub mod integrity_pcm;
pub mod latency;
#[cfg(feature = "realtime-audit")]
pub mod realtime_audit;

#[cfg(all(test, feature = "realtime-audit"))]
#[global_allocator]
static AUDIT_ALLOCATOR: realtime_audit::Allocator = realtime_audit::Allocator;
#[cfg(feature = "decode")]
pub mod native;
pub mod output_tail;
#[cfg(feature = "decode")]
pub mod pcm_wave;
#[cfg(feature = "dsp")]
pub mod playback;
#[cfg(feature = "queue")]
pub mod queue;
#[cfg(feature = "queue")]
pub mod transport;
#[cfg(feature = "queue")]
pub use rtrb as ring;
#[cfg(feature = "device-events")]
pub mod device_events;
#[cfg(all(feature = "device-events", feature = "dsp"))]
pub mod device_samples;
#[cfg(feature = "device-volume")]
pub mod device_volume;
#[cfg(feature = "output")]
pub mod output;

#[cfg(all(test, feature = "decode"))]
mod test_support;

#[cfg(feature = "loudness")]
pub mod loudness;
#[cfg(any(feature = "output", feature = "loudness", feature = "integer-output"))]
mod source_identity;

#[cfg(feature = "integer-output")]
pub mod integer_output;
#[cfg(all(
    feature = "dop-output",
    any(
        target_os = "macos",
        target_os = "windows",
        all(target_os = "linux", feature = "dop-alsa"),
        feature = "integer-output",
        test
    )
))]
mod native_output;

#[cfg(feature = "room-capture")]
pub mod room_capture;
