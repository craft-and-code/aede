//! Bounded diagnostics suitable for display and for local support logs.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt::{self, Display, Formatter};

// Each spelling is shared by wire admission, JSON for logs, and human-readable errors.
macro_rules! cast_labels {
    ($name:ident { $($variant:ident: $wire:literal),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
        pub(super) enum $name {
            $(#[serde(rename = $wire)] $variant,)+
            #[serde(rename = "UNKNOWN")] Unknown,
        }
        impl $name {
            fn from_wire(wire: &str) -> Self {
                match wire { $($wire => Self::$variant,)+ _ => Self::Unknown }
            }
        }
        impl Display for $name {
            fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
                f.write_str(match self { $(Self::$variant => $wire,)+ Self::Unknown => "UNKNOWN" })
            }
        }
    };
}

cast_labels!(PlayerState {
    Idle: "IDLE",
    Loading: "IDLE/LOADING",
    Buffering: "BUFFERING",
    Playing: "PLAYING",
    Paused: "PAUSED"
});

impl PlayerState {
    pub(super) fn from_status(status: &Value) -> Self {
        if status["playerState"] == "IDLE" && status["extendedStatus"]["playerState"] == "LOADING" {
            Self::Loading
        } else {
            Self::from_wire(status["playerState"].as_str().unwrap_or_default())
        }
    }
}

cast_labels!(Kind {
    LoadFailed: "LOAD_FAILED",
    LoadCancelled: "LOAD_CANCELLED",
    InvalidRequest: "INVALID_REQUEST",
    LaunchError: "LAUNCH_ERROR",
    InvalidPlayerState: "INVALID_PLAYER_STATE",
    Error: "ERROR",
    Idle: "IDLE"
});
cast_labels!(Reason {
    InvalidCommand: "INVALID_COMMAND",
    InvalidParams: "INVALID_PARAMS",
    InvalidSession: "INVALID_MEDIA_SESSION_ID",
    InvalidRequestId: "INVALID_REQUEST_ID",
    SkipLimit: "SKIP_LIMIT_REACHED",
    NotSupported: "NOT_SUPPORTED",
    LanguageNotSupported: "LANGUAGE_NOT_SUPPORTED",
    EndOfQueue: "END_OF_QUEUE",
    DuplicateRequestId: "DUPLICATE_REQUEST_ID",
    VideoRequired: "VIDEO_DEVICE_REQUIRED",
    PremiumRequired: "PREMIUM_ACCOUNT_REQUIRED",
    AppError: "APP_ERROR",
    AuthenticationExpired: "AUTHENTICATION_EXPIRED",
    StreamLimit: "CONCURRENT_STREAM_LIMIT",
    ParentalRestriction: "PARENTAL_CONTROL_RESTRICTED",
    ContentFiltered: "CONTENT_FILTERED",
    RegionUnavailable: "NOT_AVAILABLE_IN_REGION",
    AlreadyPlaying: "CONTENT_ALREADY_PLAYING",
    InvalidRequest: "INVALID_REQUEST",
    GenericLoadError: "GENERIC_LOAD_ERROR",
    Error: "ERROR",
    Cancelled: "CANCELLED",
    Interrupted: "INTERRUPTED",
    Unspecified: "UNSPECIFIED"
});

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
enum Severity {
    Unknown,
    Recoverable,
    Critical,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Rejection {
    kind: Kind,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<Reason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    detailed_error_code: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    player_error_code: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    severity: Option<Severity>,
}

impl Rejection {
    pub(super) fn receiver(payload: &Value) -> Self {
        let field = |name: &str| {
            payload
                .get(name)
                .filter(|v| !v.is_null())
                .or_else(|| payload["error"].get(name))
        };
        Self {
            kind: Kind::from_wire(payload["type"].as_str().unwrap_or_default()),
            reason: field("reason")
                .and_then(Value::as_str)
                .map(Reason::from_wire),
            detailed_error_code: field("detailedErrorCode")
                .and_then(Value::as_i64)
                .or_else(|| field("errorCode").and_then(Value::as_i64)),
            player_error_code: field("playerErrorCode").and_then(Value::as_i64),
            severity: field("severity").and_then(Value::as_i64).map(|n| match n {
                1 => Severity::Recoverable,
                2 => Severity::Critical,
                _ => Severity::Unknown,
            }),
        }
    }
    pub(super) fn idle(status: &Value) -> Self {
        let reason = match status["idleReason"].as_str() {
            Some("ERROR") => Reason::Error,
            Some("CANCELLED") => Reason::Cancelled,
            Some("INTERRUPTED") => Reason::Interrupted,
            None if status["idleReason"].is_null() => Reason::Unspecified,
            _ => Reason::Unknown,
        };
        Self {
            kind: Kind::Idle,
            reason: Some(reason),
            ..Self::receiver(status)
        }
    }
}

impl Display for Rejection {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.kind)?;
        let mut details = Vec::new();
        if let Some(reason) = self.reason {
            if self.kind == Kind::Idle {
                write!(f, "/{reason}")?;
            } else {
                details.push(format!("reason {reason}"));
            }
        }
        if let Some(code) = self.detailed_error_code {
            details.push(format!("code {code}"));
        }
        if let Some(code) = self.player_error_code {
            details.push(format!("player code {code}"));
        }
        if let Some(level) = self.severity {
            details.push(format!(
                "severity {}",
                match level {
                    Severity::Critical => "CRITICAL",
                    Severity::Recoverable => "RECOVERABLE",
                    Severity::Unknown => "UNKNOWN",
                }
            ));
        }
        if !details.is_empty() {
            write!(f, "; {}", details.join(", "))?;
        }
        Ok(())
    }
}

/// Receiver-provided error codes and bounded status observations for one explicit
/// live Cast attempt. Its serialized form contains no arbitrary strings.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct CastLiveReport {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) elapsed_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) media_status_count: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) last_player_state: Option<PlayerState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) rebuffering_count: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) playback: Option<Rejection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) stop: Option<Rejection>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(super) stop_unconfirmed: bool,
}
