//! Complete local lyrics delivery, separate from the PCM playback timeline.

use super::auth::confirm_access;
use super::*;
use aede_core::lyrics::{self, CurrentTrack, ReadError, Source, TimingCache};
use aede_core::model::{AudioFile, Track};
use std::borrow::Cow;
use std::io::{self, Write};

const MAX_INPUT_BYTES: usize = lyrics::MAX_INPUT_BYTES;
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
const WORKER_TIMEOUT: Duration = Duration::from_secs(10);

pub(super) fn routes() -> Router<ApiState> {
    Router::new().route("/api/v1/lyrics", get(read))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Parameters {
    track: String,
    summary: Option<bool>,
}

struct Selected {
    reference: String,
    path: PathBuf,
    size: u64,
    mtime: u64,
    mtime_subseconds: u32,
    tag: Option<String>,
    sidecar: Option<PathBuf>,
    discover_adjacent: bool,
}

fn presentation_sidecar<'a>(track: &Track, file: &'a AudioFile) -> Option<Cow<'a, Path>> {
    if track.image_member.is_some() {
        return None;
    }
    lyrics::preferred_sidecar(
        Path::new(&file.path),
        file.lyrics_path.as_deref().map(Path::new),
    )
    .ok()
    .flatten()
}

/// Album and single-track views can provide current timing without sending the words.
/// General catalogue pages keep the inexpensive presence lookup.
pub(crate) fn presentation_state(
    catalog: &Catalog,
    track: &Track,
    file: &AudioFile,
    timing: Option<&TimingCache>,
) -> (bool, Option<bool>) {
    if track.sacd.is_some() || track.image_member.is_some() && catalog.image_entry(track).is_none()
    {
        return (false, None);
    }
    let path = Path::new(&file.path);
    let tag = file.first_tag("lyrics");
    if let Some(timing) = timing
        && let Some(&mtime_subseconds) = catalog.file_mtime_subseconds.get(&file.path)
    {
        let sidecar = presentation_sidecar(track, file);
        if tag.is_none() && sidecar.is_none() {
            return (false, None);
        }
        if let Ok(synced) = timing.read(CurrentTrack {
            path,
            size: file.size,
            mtime: file.mtime,
            mtime_subseconds,
            tag,
            sidecar: sidecar.as_deref(),
        }) {
            return (synced.is_some(), synced);
        }
    }
    let available = if track.image_member.is_some() {
        // A selected member cannot borrow the container's adjacent LRC.
        tag.is_some_and(|text| {
            text.len() <= MAX_INPUT_BYTES
                && lyrics::from_tag(&file.path, text).is_some_and(|words| words.has_words())
        })
    } else {
        lyrics::has_source(path, tag, file.lyrics_path.as_deref().map(Path::new))
    };
    (available, None)
}

fn select(catalog: &Catalog, requested: &EntityRef) -> Result<Selected, ApiError> {
    let id = requested.resolve(catalog).ok_or_else(|| {
        error(
            StatusCode::NOT_FOUND,
            "entity_not_found",
            "no track matches this reference in the current catalog",
        )
    })?;
    let track = catalog.track(id).ok_or_else(unavailable)?;
    if track.image_member.is_some() && catalog.image_entry(track).is_none() {
        return Err(read_failure(ReadError::SourceChanged));
    }
    let file = catalog.file_of_track(track).ok_or_else(unavailable)?;
    let mtime_subseconds = catalog
        .file_mtime_subseconds
        .get(&file.path)
        .copied()
        .ok_or_else(|| read_failure(ReadError::SourceChanged))?;
    let tag = file.first_tag("lyrics").filter(|_| track.sacd.is_none());
    if tag.is_some_and(|text| text.len() > MAX_INPUT_BYTES) {
        return Err(too_large());
    }
    let discover_adjacent = track.sacd.is_none() && track.image_member.is_none();
    Ok(Selected {
        reference: reference(catalog, EntityKind::Track, id).ok_or_else(unavailable)?,
        path: PathBuf::from(&file.path),
        size: file.size,
        mtime: file.mtime,
        mtime_subseconds,
        tag: tag.map(str::to_owned),
        sidecar: file
            .lyrics_path
            .as_ref()
            .filter(|_| discover_adjacent)
            .map(PathBuf::from),
        discover_adjacent,
    })
}

#[derive(Serialize)]
struct Answer<'a> {
    track: &'a str,
    lyrics: Option<Words<'a>>,
}

#[derive(Serialize)]
struct Words<'a> {
    source: &'static str,
    synced: bool,
    lines: Vec<Line<'a>>,
}

#[derive(Serialize)]
struct Line<'a> {
    at_ms: Option<u64>,
    text: &'a str,
}

fn too_large() -> ApiError {
    error(
        StatusCode::PAYLOAD_TOO_LARGE,
        "lyrics_too_large",
        "complete lyrics exceed the input, expansion or response size limit",
    )
}

fn read_failure(failure: ReadError) -> ApiError {
    let (status, code) = match failure {
        ReadError::SourceUnavailable => (StatusCode::NOT_FOUND, "source_unavailable"),
        ReadError::SourceChanged => (StatusCode::CONFLICT, "source_changed"),
        ReadError::SidecarUnavailable => (StatusCode::NOT_FOUND, "lyrics_unavailable"),
        ReadError::SidecarChanged => (StatusCode::CONFLICT, "lyrics_changed"),
        ReadError::TooLarge => return too_large(),
        ReadError::ReadFailed | ReadError::TagsUnavailable => {
            (StatusCode::INTERNAL_SERVER_ERROR, "lyrics_read_failed")
        }
    };
    error(status, code, failure.to_string())
}

/// Bound the serialized bytes as well as text: JSON escaping and line metadata
/// can grow well beyond the original source, even for timestamp-only lines.
#[derive(Default)]
struct LimitedJson(Vec<u8>);

impl Write for LimitedJson {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > MAX_RESPONSE_BYTES.saturating_sub(self.0.len()) {
            return Err(io::Error::other("lyrics response size limit exceeded"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn source(selected: &Selected) -> CurrentTrack<'_> {
    CurrentTrack {
        path: &selected.path,
        size: selected.size,
        mtime: selected.mtime,
        mtime_subseconds: selected.mtime_subseconds,
        tag: selected.tag.as_deref(),
        sidecar: selected.sidecar.as_deref(),
    }
}

fn serialized(selected: &Selected) -> Result<Vec<u8>, ApiError> {
    let source = source(selected);
    let lyrics = if selected.discover_adjacent {
        lyrics::read_current_with_adjacent(source)
    } else {
        lyrics::read_current(source)
    }
    .map_err(read_failure)?;
    let answer = Answer {
        track: &selected.reference,
        lyrics: lyrics.as_ref().map(|lyrics| Words {
            source: match lyrics.source {
                Source::Tag => "tag",
                Source::Sidecar => "sidecar",
            },
            synced: lyrics.synced(),
            lines: lyrics
                .lines
                .iter()
                .map(|line| Line {
                    at_ms: line.at_ms,
                    text: &line.text,
                })
                .collect(),
        }),
    };
    let mut output = LimitedJson::default();
    serde_json::to_writer(&mut output, &answer).map_err(|_| too_large())?;
    Ok(output.0)
}

async fn read(
    State(state): State<ApiState>,
    input: Result<Query<Parameters>, QueryRejection>,
    request: Request,
) -> Result<Response, ApiError> {
    let Query(parameters) = input.map_err(|rejection| invalid_query(rejection.body_text()))?;
    bounded_text(&parameters.track, "track", MAX_REFERENCE_BYTES)?;
    let requested = EntityRef::parse_token(&parameters.track)
        .filter(|reference| reference.kind == EntityKind::Track && !reference.key.trim().is_empty())
        .ok_or_else(|| invalid_query("track must be a stable track reference"))?;
    let identity = auth::SocketIdentity {
        session: request.extensions().get::<auth::Principal>().cloned(),
        administrative: request
            .extensions()
            .get::<auth::AdministrativeAccess>()
            .is_some(),
    };
    personal::empty_body(&personal::body(request).await?)?;
    let Json(bytes) = tokio::time::timeout(
        WORKER_TIMEOUT,
        inspection::inspect(state, move |state| {
            let selected =
                runtime::track_source(state, &requested, |catalog| select(catalog, &requested))?;
            let bytes = if parameters.summary == Some(true) {
                let source = source(&selected);
                let synced = if selected.discover_adjacent {
                    state.lyrics_timing.read_with_adjacent(source)
                } else {
                    state.lyrics_timing.read(source)
                }
                .map_err(read_failure)?;
                serde_json::to_vec(&serde_json::json!({
                    "track": selected.reference,
                    "available": synced.is_some(),
                    "synced": synced,
                }))
                .map_err(|_| too_large())?
            } else {
                serialized(&selected)?
            };
            confirm_access(state, &identity)?;
            Ok(bytes)
        }),
    )
    .await
    .map_err(|_| {
        error(
            StatusCode::SERVICE_UNAVAILABLE,
            "lyrics_timeout",
            "the local lyrics read did not finish in time",
        )
    })??;
    Ok(([(header::CONTENT_TYPE, "application/json")], bytes).into_response())
}

#[cfg(test)]
#[path = "lyrics_tests.rs"]
mod tests;
