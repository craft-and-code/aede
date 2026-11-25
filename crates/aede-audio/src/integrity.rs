//! Scoped evidence: decoder completion, source digests and transport/file comparisons are distinct.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Pending,
    Verified,
    MissingReference,
    Unsupported,
    Failed,
    Partial,
}
impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Verified => "verified",
            Self::MissingReference => "missing_reference",
            Self::Unsupported => "unsupported",
            Self::Failed => "failed",
            Self::Partial => "partial",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DigestEvidence {
    pub algorithm: &'static str,
    pub verdict: Verdict,
    pub expected: Option<String>,
    pub actual: Option<String>,
}
impl DigestEvidence {
    pub fn unsupported() -> Self {
        Self {
            algorithm: "md5",
            verdict: Verdict::Unsupported,
            expected: None,
            actual: None,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceReport {
    pub codec: &'static str,
    /// A selected image track never certifies its entire physical image.
    pub scope: &'static str,
    pub decoded_frames: u64,
    pub completed: bool,
    pub structure: Verdict,
    pub container_checksum: Verdict,
    pub decoded_digest: DigestEvidence,
}
#[cfg(any(feature = "decode", feature = "integrity-sha256"))]
pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
#[cfg(feature = "profiles-json")]
pub fn source_report_json(report: &SourceReport) -> serde_json::Value {
    serde_json::json!({"version":1,"codec":report.codec,"scope":report.scope,"decoded_frames":report.decoded_frames,"completed":report.completed,"structure":report.structure.as_str(),"container_checksum":report.container_checksum.as_str(),"decoded_digest":{"algorithm":report.decoded_digest.algorithm,"status":report.decoded_digest.verdict.as_str(),"reference":match report.decoded_digest.verdict {Verdict::Unsupported=>"unavailable",Verdict::MissingReference=>"none",_=>"embedded"},"expected":report.decoded_digest.expected,"actual":report.decoded_digest.actual}})
}

#[cfg(feature = "integrity-sha256")]
#[path = "integrity_sha256.rs"]
mod sha256;
#[cfg(feature = "integrity-sha256")]
pub use sha256::{FileAudit, TransportDigest, audit_file};

/// Device queue observations, distinct from source verification and DSP measurements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutputHealth {
    /// Driver callback-to-playback estimate in microseconds and callback frames; not acoustic latency.
    pub device_latency: Option<(u32, u32)>,
    pub sample_rate: u32,
    pub capacity_frames: usize,
    pub queued_frames: usize,
    pub underrun_frames: u64,
    pub driver_xruns: u64,
}
#[cfg(feature = "profiles-json")]
pub fn evidence_json(
    source: Option<serde_json::Value>,
    transport: Option<serde_json::Value>,
    output: Option<OutputHealth>,
) -> serde_json::Value {
    serde_json::json!({"version":1,"source":source,"transport":transport,"output":output.map(|p|serde_json::json!({"sample_rate":p.sample_rate,"capacity_frames":p.capacity_frames,"queued_frames":p.queued_frames,"underrun_frames":p.underrun_frames,"driver_xruns":p.driver_xruns,"device_latency":p.device_latency.map(|(delay,frames)|serde_json::json!({"scope":"driver_callback_to_playback","delay_ms":f64::from(delay)/1000.,"callback_frames":frames,"callback_ms":f64::from(frames)*1000./f64::from(p.sample_rate)}))}))})
}
/// Validate source evidence once in the shared SDK before a native client publishes it.
#[cfg(feature = "profiles-json")]
pub fn validate_source_json(value: &serde_json::Value) -> Result<(), String> {
    let valid_status = |v: &serde_json::Value| {
        matches!(
            v.as_str(),
            Some(
                "pending" | "verified" | "missing_reference" | "unsupported" | "failed" | "partial"
            )
        )
    };
    let digest = &value["decoded_digest"];
    let hex = |v: &serde_json::Value| {
        v.is_null()
            || v.as_str()
                .is_some_and(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
    };
    if value["version"] != 1
        || !matches!(
            value["scope"].as_str(),
            Some("audio_stream" | "image_selection")
        )
        || !value["codec"]
            .as_str()
            .is_some_and(|v| !v.is_empty() && v.len() <= 128)
        || value["decoded_frames"].as_u64().is_none()
        || value["completed"].as_bool().is_none()
        || !valid_status(&value["structure"])
        || !valid_status(&value["container_checksum"])
        || digest["algorithm"] != "md5"
        || !valid_status(&digest["status"])
        || !hex(&digest["expected"])
        || !hex(&digest["actual"])
    {
        return Err("Invalid source-integrity evidence.".into());
    }
    Ok(())
}
#[cfg(all(feature = "profiles-json", feature = "integrity-sha256"))]
pub fn transport_json(
    digest: &TransportDigest,
    status: Verdict,
    expected: Option<&str>,
) -> serde_json::Value {
    let supplied = expected.is_some();
    let expected = expected.and_then(|v| sha256::reference(v).ok());
    let status = if supplied && expected.is_none()
        || status == Verdict::Verified
            && !expected
                .as_ref()
                .is_some_and(|v| digest.compare(digest.epoch(), digest.frames(), v).is_ok())
    {
        Verdict::Failed
    } else {
        status
    };
    serde_json::json!({"scope":"received_f32le_before_client_dsp","algorithm":"sha256","status":status.as_str(),"epoch":digest.epoch(),"frames":digest.frames(),"actual":digest.digest(),"expected":expected})
}

/// Evidence for explicitly negotiated double-precision PCM, before client DSP.
#[cfg(all(feature = "profiles-json", feature = "integrity-sha256"))]
pub fn transport_f64_json(
    digest: &TransportDigest,
    status: Verdict,
    expected: Option<&str>,
) -> serde_json::Value {
    let mut report = transport_json(digest, status, expected);
    report["scope"] = "received_f64le_before_client_dsp".into();
    report
}

#[cfg(all(feature = "profiles-json", feature = "integrity-sha256"))]
pub fn file_audit_json(a: &FileAudit) -> serde_json::Value {
    serde_json::json!({"version":1,"scope":"whole_file_bytes","algorithm":"sha256","status":a.verdict.as_str(),"bytes":a.bytes,"actual":a.sha256,"expected":a.expected})
}
