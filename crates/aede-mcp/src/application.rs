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
choices!(MoodOperation {
    List,
    ShowEmpty,
    Open,
    Tracks,
    Play,
    Set,
    SetColour,
    Status,
    Extract,
    StopExtraction,
    RetryTracking
});
choices!(ViewerOperation {
    Status,
    Select,
    Next,
    Previous,
    Play,
    Pause,
    Close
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

/// File-tag commands use an administrator's editor; Review opens the local human confirmation.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FileTagOperation {
    Status,
    List,
    Fields,
    Add,
    Import,
    Play,
    Select,
    Remove,
    Reorder,
    Number,
    Stage,
    Discard,
    Restore,
    Verify,
    Review,
    CancelReview,
    Pictures,
    Picture,
    Analyze,
    Recordings,
    ChooseRecording,
    Editions,
    MoreEditions,
    Positions,
    ChooseEdition,
    ChoosePosition,
    Propose,
    Musicbrainz,
    IncludeExcluded,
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
        reference: Option<String>,
        field: Option<String>,
        id: Option<String>,
        role: Option<u8>,
        first: Option<u16>,
        position: Option<String>,
        enabled: Option<bool>,
        offset: Option<u32>,
        limit: Option<u8>,
    },
    Moods {
        operation: MoodOperation,
        id: Option<String>,
        offset: Option<u32>,
        limit: Option<u8>,
        name: Option<String>,
        tags: Option<Vec<String>>,
        genres: Option<Vec<String>>,
        colour: Option<String>,
    },
    OpenArtwork {},
    ImageViewer {
        operation: ViewerOperation,
        image: Option<u16>,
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

fn is_collection_id(value: &str) -> bool {
    [("collection-", 64), ("collection-legacy-", 32)]
        .into_iter()
        .any(|(prefix, length)| {
            value.strip_prefix(prefix).is_some_and(|id| {
                id.len() == length
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            })
        })
}

fn is_collection_key(key: &str) -> bool {
    let identity = key
        .strip_prefix("@phemios/local/")
        .or_else(|| key.strip_prefix("@phemios/server/"))
        .unwrap_or(key);
    is_collection_id(identity)
}

/// Validate an exact unqualified target for integrated playback.
pub fn playback_reference(value: &str) -> bool {
    value.len() <= 8192
        && !value.chars().any(char::is_control)
        && value.split_once(':').is_some_and(|(kind, key)| match kind {
            "collection" => is_collection_id(key),
            "release" | "artist" | "track" => {
                !key.starts_with("@phemios/")
                    && key
                        .chars()
                        .next()
                        .is_some_and(|first| !first.is_whitespace())
            }
            _ => false,
        })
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
                    if kind == "collection" {
                        return is_collection_key(key);
                    }
                    [
                        "release",
                        "artist",
                        "track",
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
        let file_reference = |value: &str| {
            text(value, 8192)
                && value.split_once(':').is_some_and(|(kind, key)| {
                    matches!(kind, "track" | "video") && !key.trim().is_empty()
                })
        };
        let page = |limit: Option<u8>| limit.is_none_or(|value| (1..=50).contains(&value));
        let small = value.to_string().len() <= 12_288;
        let valid = match self {
            Self::FileTags {
                operation,
                references,
                edits,
                reference: target,
                field,
                id,
                role,
                first,
                position,
                enabled,
                limit,
                ..
            } => {
                let file = target.as_deref().is_some_and(file_reference);
                let keys = references.as_ref().is_some_and(|rows| {
                    rows.len() <= 256 && rows.iter().all(|v| file_reference(v))
                });
                let field_name = |key: &str| !key.is_empty() && text(key, 128);
                let musicbrainz_id = id.as_deref().is_some_and(|id| {
                    id.len() == 36
                        && id.bytes().enumerate().all(|(index, byte)| {
                            if [8, 13, 18, 23].contains(&index) {
                                byte == b'-'
                            } else {
                                byte.is_ascii_hexdigit()
                            }
                        })
                });
                use FileTagOperation as Op;
                match operation {
                    Op::Status
                    | Op::Verify
                    | Op::Review
                    | Op::CancelReview
                    | Op::MoreEditions
                    | Op::Propose => only(&["type", "operation"]),
                    Op::List | Op::Recordings | Op::Editions | Op::Positions => {
                        only(&["type", "operation", "offset", "limit"]) && page(*limit)
                    }
                    Op::Fields => {
                        only(&["type", "operation", "reference", "field", "offset", "limit"])
                            && file
                            && field.as_deref().is_none_or(field_name)
                            && page(*limit)
                    }
                    Op::Add | Op::Discard | Op::Remove => {
                        only(&["type", "operation", "references"])
                            && keys
                            && references.as_ref().is_some_and(|rows| !rows.is_empty())
                    }
                    Op::Select | Op::Reorder => only(&["type", "operation", "references"]) && keys,
                    Op::Number => only(&["type", "operation", "first"]) && *first != Some(0),
                    Op::Restore => {
                        only(&["type", "operation", "reference", "field"])
                            && file
                            && field.as_deref().is_some_and(field_name)
                    }
                    Op::Stage => {
                        only(&["type", "operation", "edits"])
                            && edits.as_ref().is_some_and(|rows| {
                                !rows.is_empty()
                                    && rows.len() <= 128
                                    && rows.iter().all(|v| {
                                        file_reference(&v.reference)
                                            && field_name(&v.field)
                                            && v.values.len() <= 32
                                            && v.values
                                                .iter()
                                                .all(|v| v.len() <= 4096 && !v.contains('\0'))
                                    })
                            })
                    }
                    Op::Analyze | Op::Play => only(&["type", "operation", "reference"]) && file,
                    Op::Import => {
                        only(&["type", "operation", "reference"])
                            && target.as_deref().is_some_and(|target| {
                                reference(target)
                                    && matches!(
                                        target.split_once(':').map(|(kind, _)| kind),
                                        Some("release" | "artist" | "label")
                                    )
                            })
                    }
                    Op::ChooseRecording | Op::ChooseEdition | Op::Musicbrainz => {
                        only(&["type", "operation", "id"]) && musicbrainz_id
                    }
                    Op::ChoosePosition => {
                        only(&["type", "operation", "position"])
                            && position.as_deref().is_some_and(|value| {
                                value.split_once(':').is_some_and(|(disc, track)| {
                                    [disc, track].iter().all(|number| {
                                        number.len() <= 5
                                            && number.bytes().all(|b| b.is_ascii_digit())
                                            && number.parse::<u16>().is_ok_and(|value| value > 0)
                                    })
                                })
                            })
                    }
                    Op::IncludeExcluded => {
                        only(&["type", "operation", "enabled"]) && enabled.is_some()
                    }
                    Op::Pictures => {
                        let audio =
                            |value: &str| file_reference(value) && value.starts_with("track:");
                        only(&[
                            "type",
                            "operation",
                            "reference",
                            "references",
                            "offset",
                            "limit",
                        ]) && page(*limit)
                            && match (target.as_deref(), references.as_ref()) {
                                (Some(target), None) => audio(target),
                                (None, Some(rows)) => {
                                    keys && !rows.is_empty() && rows.iter().all(|v| audio(v))
                                }
                                _ => false,
                            }
                    }
                    Op::Picture => {
                        only(&["type", "operation", "reference", "id", "role", "offset"])
                            && file
                            && target
                                .as_deref()
                                .is_some_and(|target| target.starts_with("track:"))
                            && role.is_some()
                            && id.as_deref().is_some_and(|id| {
                                id.len() == 64
                                    && id
                                        .bytes()
                                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                            })
                    }
                }
            }
            Self::Moods {
                operation,
                id,
                offset,
                limit,
                name,
                tags,
                genres,
                colour,
            } => {
                let mood_id = id
                    .as_deref()
                    .is_some_and(|id| !id.trim().is_empty() && text(id, 128));
                let criteria = |values: &Vec<String>| {
                    values.len() <= 32
                        && values
                            .iter()
                            .all(|v| !v.trim().is_empty() && !v.contains(',') && text(v, 128))
                };
                match operation {
                    MoodOperation::List | MoodOperation::Tracks => {
                        only(&["type", "operation", "offset", "limit"]) && page(*limit)
                    }
                    MoodOperation::Open => {
                        only(&["type", "operation", "id", "offset"])
                            && mood_id
                            && offset.is_none_or(|value| value.is_multiple_of(50))
                    }
                    MoodOperation::Set => {
                        only(&["type", "operation", "id", "name", "tags", "genres"])
                            && (id.is_none() || mood_id)
                            && (name.is_some() || tags.is_some() || genres.is_some())
                            && name
                                .as_deref()
                                .is_none_or(|name| !name.trim().is_empty() && text(name, 100))
                            && tags.as_ref().is_none_or(criteria)
                            && genres.as_ref().is_none_or(criteria)
                    }
                    MoodOperation::SetColour => {
                        only(&["type", "operation", "id", "colour"])
                            && mood_id
                            && colour.as_deref().is_none_or(|value| {
                                value.strip_prefix('#').is_some_and(|hex| {
                                    hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit())
                                })
                            })
                    }
                    _ => only(&["type", "operation"]),
                }
            }
            Self::ImageViewer { operation, image } => match operation {
                ViewerOperation::Select => {
                    only(&["type", "operation", "image"])
                        && image.is_some_and(|index| (1..=200).contains(&index))
                }
                _ => only(&["type", "operation"]),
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
                if target.starts_with("collection:") {
                    reference(target) && loved.is_some() && only(&["type", "reference", "loved"])
                } else {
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
            }
            _ => true,
        };
        (small && valid)
            .then_some(())
            .ok_or_else(|| "Invalid Phémios application command".into())
    }
}
