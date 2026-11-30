//! Explicit application operations; no arbitrary HTTP, IPC, credentials or filesystem access.
use serde::{Deserialize, Serialize};
use serde_json::Value;

macro_rules! choices {
    ($name:ident { $($variant:ident),+ $(,)? }) => {
        #[doc = "Finite application command vocabulary."]
        #[derive(Clone, Debug, Deserialize, Serialize)]
        #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $(#[doc = stringify!($variant)] $variant),+ }
    };
}
choices!(SearchKind {
    Artists,
    Albums,
    Tracks,
    Collections,
    Works,
    Recordings,
    ReleaseGroups
});
choices!(QueueOperation {
    List,
    Append,
    Remove,
    Clear,
    Play
});
choices!(RadioOperation {
    Status,
    Search,
    Play,
    Pause,
    Resume,
    Stop
});
choices!(PodcastOperation {
    Status,
    Subscriptions,
    Episodes,
    Play,
    Pause,
    Resume,
    Stop
});
choices!(MtvOperation {
    Status,
    Catalogue,
    Select,
    Play,
    Pause,
    Stop,
    Volume,
    Seek
});
choices!(TelevisionOperation {
    Discover,
    Inspect,
    Start,
    Stop,
    Status
});
choices!(Protocol {
    Airplay,
    Chromecast
});
choices!(Content { Audio, Video });
choices!(Preference {
    Appearance,
    Navigation,
    Home,
    Shortcuts,
    Audio,
    Duration,
    KeepAwake,
    Spectrum,
    SpectrumStyle,
    Visualizer,
    SessionIdleMinutes
});

/// Patch only the requested catalogue controls; omitted fields retain their value.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Filters {
    pub query: Option<String>,
    pub genre: Option<String>,
    pub year: Option<i32>,
    pub recent: Option<bool>,
    pub display: Option<String>,
    pub sort: Option<String>,
    pub reverse: Option<bool>,
}

/// File-tag commands prepare drafts only; disk publication remains a human UI action.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FileTagOperation {
    List,
    Add,
    Stage,
    Discard,
}
/// One explicit text-field draft for an already selected catalogue track.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct TagDraft {
    /// Exact track identity, never a filesystem path.
    pub reference: String,
    /// Standard field or supported extended key returned by the editor.
    pub field: String,
    /// Empty removes the field; multiple values retain their boundaries.
    pub values: Vec<String>,
}

/// Commands use the selected Phémios account, its parental admission and its existing actors.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    Capabilities,
    FileTags {
        operation: FileTagOperation,
        references: Option<Vec<String>>,
        edits: Option<Vec<TagDraft>>,
        offset: Option<u32>,
        limit: Option<u8>,
    },
    Search {
        query: String,
        kind: SearchKind,
        offset: Option<u32>,
        limit: Option<u8>,
    },
    Navigate {
        route: String,
    },
    Filters {
        values: Filters,
    },
    Preference {
        key: Preference,
        value: Option<Value>,
    },
    Queue {
        operation: QueueOperation,
        reference: Option<String>,
        occurrence: Option<u32>,
        offset: Option<u32>,
        limit: Option<u8>,
    },
    Volume {
        value: f64,
    },
    Seek {
        position_ms: u64,
    },
    Radio {
        operation: RadioOperation,
        query: Option<String>,
        uuid: Option<String>,
        offset: Option<u32>,
        limit: Option<u8>,
    },
    Podcast {
        operation: PodcastOperation,
        feed: Option<String>,
        episode: Option<String>,
        offset: Option<u32>,
        limit: Option<u8>,
    },
    Mtv {
        operation: MtvOperation,
        channel: Option<String>,
        year: Option<u16>,
        value: Option<f64>,
        position_ms: Option<u64>,
    },
    Television {
        operation: TelevisionOperation,
        protocol: Protocol,
        device: Option<String>,
        content: Option<Content>,
        replace: Option<bool>,
        recognized: Option<bool>,
    },
    Annotation {
        reference: String,
        loved: Option<bool>,
        rating: Option<u8>,
        clear_rating: Option<bool>,
        note: Option<String>,
        clear_note: Option<bool>,
        tags: Option<Vec<String>>,
    },
}

#[cfg(test)]
#[path = "application_tests.rs"]
mod tests;
impl Command {
    /// Bound payloads and reject invalid numeric values before dispatching to the UI.
    pub fn validate(&self) -> Result<(), String> {
        let value = serde_json::to_value(self).map_err(|_| "Invalid application command")?;
        let row = value.as_object().ok_or("Invalid application command")?;
        let only = |names: &[&str]| {
            row.iter()
                .all(|(name, value)| value.is_null() || names.contains(&name.as_str()))
        };
        let text = |value: &str, limit: usize| {
            value.len() <= limit && !value.chars().any(char::is_control)
        };
        let reference = |value: &str| {
            text(value, 8192)
                && value.split_once(':').is_some_and(|(kind, key)| {
                    [
                        "release",
                        "artist",
                        "track",
                        "collection",
                        "recording",
                        "work",
                        "label",
                        "release_group",
                        "genre",
                    ]
                    .contains(&kind)
                        && !key.trim().is_empty()
                })
        };
        let page = |limit: Option<u8>| limit.is_none_or(|value| (1..=50).contains(&value));
        let small = value.to_string().len() <= 12_288;
        let valid = match self {
            Self::FileTags {
                operation,
                references,
                edits,
                limit,
                ..
            } => match operation {
                FileTagOperation::List => {
                    only(&["type", "operation", "offset", "limit"]) && page(*limit)
                }
                FileTagOperation::Add | FileTagOperation::Discard => {
                    only(&["type", "operation", "references"])
                        && references.as_ref().is_some_and(|rows| {
                            !rows.is_empty()
                                && rows.len() <= 256
                                && rows.iter().all(|v| {
                                    (v.starts_with("track:") || v.starts_with("video:"))
                                        && reference(v)
                                })
                        })
                }
                FileTagOperation::Stage => {
                    only(&["type", "operation", "edits"])
                        && edits.as_ref().is_some_and(|rows| {
                            !rows.is_empty()
                                && rows.len() <= 128
                                && rows.iter().all(|v| {
                                    (v.reference.starts_with("track:")
                                        || v.reference.starts_with("video:"))
                                        && reference(&v.reference)
                                        && !v.field.is_empty()
                                        && text(&v.field, 128)
                                        && v.values.len() <= 32
                                        && v.values
                                            .iter()
                                            .all(|v| v.len() <= 4096 && !v.contains('\0'))
                                })
                        })
                }
            },
            Self::Search { query, limit, .. } => {
                !query.trim().is_empty() && text(query, 512) && page(*limit)
            }
            Self::Navigate { route } => {
                route.starts_with("#/")
                    && route.len() <= 8192
                    && !route.chars().any(char::is_control)
            }
            Self::Filters { values } => {
                values.display.as_deref().is_none_or(|value| {
                    matches!(value, "grid" | "list" | "cover-flow" | "cover_flow")
                }) && values
                    .sort
                    .as_deref()
                    .is_none_or(|value| matches!(value, "title" | "date"))
                    && values.year.is_none_or(|value| (0..=9999).contains(&value))
            }
            Self::Volume { value } => value.is_finite() && (0.0..=1.0).contains(value),
            Self::Seek { position_ms } => *position_ms <= 7 * 86400 * 1000,
            Self::Queue {
                operation,
                reference: target,
                occurrence,
                limit,
                ..
            } => match operation {
                QueueOperation::List => {
                    only(&["type", "operation", "offset", "limit"]) && page(*limit)
                }
                QueueOperation::Append => {
                    only(&["type", "operation", "reference"])
                        && target.as_deref().is_some_and(reference)
                }
                QueueOperation::Remove | QueueOperation::Play => {
                    only(&["type", "operation", "occurrence"]) && occurrence.is_some()
                }
                QueueOperation::Clear => only(&["type", "operation"]),
            },
            Self::Radio {
                operation,
                query,
                uuid,
                limit,
                ..
            } => match operation {
                RadioOperation::Search => {
                    only(&["type", "operation", "query", "offset", "limit"])
                        && query
                            .as_ref()
                            .is_some_and(|value| !value.trim().is_empty() && text(value, 512))
                        && page(*limit)
                }
                RadioOperation::Play => {
                    only(&["type", "operation", "uuid"])
                        && uuid.as_ref().is_some_and(|value| {
                            let parts: Vec<_> = value.split('-').collect();
                            parts.len() == 5
                                && parts.iter().zip([8, 4, 4, 4, 12]).all(|(part, length)| {
                                    part.len() == length
                                        && part.bytes().all(|byte| byte.is_ascii_hexdigit())
                                })
                        })
                }
                _ => only(&["type", "operation"]),
            },
            Self::Podcast {
                operation,
                feed,
                episode,
                limit,
                ..
            } => match operation {
                PodcastOperation::Subscriptions => {
                    only(&["type", "operation", "offset", "limit"]) && page(*limit)
                }
                PodcastOperation::Episodes | PodcastOperation::Play => {
                    let fields = if matches!(operation, PodcastOperation::Play) {
                        &["type", "operation", "feed", "episode"][..]
                    } else {
                        &["type", "operation", "feed", "offset", "limit"][..]
                    };
                    only(fields)
                        && page(*limit)
                        && feed.as_ref().is_some_and(|value| {
                            text(value, 2048)
                                && (value.starts_with("https://") || value.starts_with("http://"))
                        })
                        && episode
                            .as_ref()
                            .is_none_or(|value| !value.is_empty() && text(value, 4096))
                }
                _ => only(&["type", "operation"]),
            },
            Self::Mtv {
                operation,
                channel,
                year,
                value,
                position_ms,
            } => match operation {
                MtvOperation::Select => {
                    only(&["type", "operation", "channel", "year"])
                        && (channel.is_some() || year.is_some())
                        && channel
                            .as_ref()
                            .is_none_or(|value| !value.trim().is_empty() && text(value, 64))
                        && year.is_none_or(|value| value == 0 || (1900..=2100).contains(&value))
                }
                MtvOperation::Volume => {
                    only(&["type", "operation", "value"])
                        && value
                            .is_some_and(|value| value.is_finite() && (0.0..=1.0).contains(&value))
                }
                MtvOperation::Seek => {
                    only(&["type", "operation", "position_ms"])
                        && position_ms.is_some_and(|value| value <= 604_800_000)
                }
                _ => only(&["type", "operation"]),
            },
            Self::Television {
                operation,
                protocol,
                device,
                content,
                recognized,
                ..
            } => match operation {
                TelevisionOperation::Inspect => {
                    only(&["type", "operation", "protocol", "device"])
                        && matches!(protocol, Protocol::Chromecast)
                        && device.as_ref().is_some_and(|value| text(value, 64))
                }
                TelevisionOperation::Start => match protocol {
                    Protocol::Chromecast => {
                        device.as_ref().is_some_and(|value| text(value, 64))
                            && *recognized == Some(true)
                            && !matches!(content, Some(Content::Audio))
                    }
                    Protocol::Airplay => only(&["type", "operation", "protocol", "content"]),
                },
                _ => only(&["type", "operation", "protocol"]),
            },
            Self::Annotation {
                reference: target,
                loved,
                rating,
                clear_rating,
                note,
                clear_note,
                tags,
                ..
            } => {
                reference(target)
                    && (loved.is_some()
                        || rating.is_some()
                        || *clear_rating == Some(true)
                        || note.is_some()
                        || *clear_note == Some(true)
                        || tags.is_some())
                    && rating.is_none_or(|value| (1..=5).contains(&value))
                    && !(rating.is_some() && *clear_rating == Some(true))
                    && !(note.is_some() && *clear_note == Some(true))
                    && tags.as_ref().is_none_or(|values| {
                        values.len() <= 100
                            && values
                                .iter()
                                .all(|value| !value.trim().is_empty() && text(value, 256))
                    })
            }
            _ => true,
        };
        (small && valid)
            .then_some(())
            .ok_or_else(|| "Invalid Phémios application command".into())
    }
}
