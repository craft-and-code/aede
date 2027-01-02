//! Fingerprints an administrator chooses to add to AcoustID's public database.
//!
//! Reading the list contacts nobody. Each POST sends only the tracks it names, in one request. The
//! client sends the next batch only after this answer, so stopping it stops the contribution.
use super::*;
use aede_core::{
    acoustid,
    acoustid_submission::{self as submission, Ledger, MAX_BATCH, Refusal, Sent, Survey},
    fingerprint::{self, Fingerprint},
    http,
};
use std::collections::BTreeMap;

const PAGE: usize = 100;
/// One slow file must not hold the request until the client gives up.
const FILE_TIMEOUT: Duration = Duration::from_secs(30);
static SUBMISSIONS: Semaphore = Semaphore::const_new(1);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Page {
    #[serde(default)]
    offset: usize,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Contribution {
    references: Vec<String>,
    #[serde(default)]
    service_keys: Option<FetchServiceKeys>,
}
struct Keys {
    application: String,
    user: String,
}

pub(super) fn routes() -> Router<ApiState> {
    Router::new().route(
        "/api/admin/v1/library-tools/acoustid",
        get(read).post(contribute),
    )
}

/// The list names every file of the library, so a filtered account is refused.
fn admission(state: &ApiState, access: &Access) -> Result<(), ApiError> {
    confirm(state, access)?;
    if parental::filters_catalogue(state) {
        return Err(error(
            StatusCode::FORBIDDEN,
            "maintenance_filtered_account",
            "contributing requires an unfiltered administrator",
        ));
    }
    Ok(())
}

fn ledger(state: &ApiState) -> Result<Ledger, ApiError> {
    Ledger::load(&submission::ledger_path(&state.data_dir)).map_err(|_| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "acoustid_ledger_unavailable",
            "the record of earlier contributions is unreadable; it was left untouched",
        )
    })
}

async fn read(
    State(state): State<ApiState>,
    input: Result<Query<Page>, QueryRejection>,
    request: Request,
) -> Result<Json<Value>, ApiError> {
    let access = access(&state, &request)?;
    let Query(page) = input.map_err(|rejection| invalid_query(rejection.body_text()))?;
    personal::empty_body(&personal::body(request).await?)?;
    inspection::inspect(state, move |state| {
        admission(state, &access)?;
        let held = held_read(state, &access)?;
        let survey = submission::survey(&held.catalog, &held.sources, &ledger(state)?);
        let items: Vec<_> = survey
            .candidates
            .iter()
            .skip(page.offset)
            .take(PAGE)
            .filter_map(|row| {
                let track = held.catalog.track(row.track)?;
                let release = track.release_id.and_then(|id| held.catalog.release(id));
                let artist = held
                    .catalog
                    .credits_on(EntityKind::Track, track.id)
                    .into_iter()
                    .find(|(_, role)| *role == "main")
                    .map(|(artist, _)| artist.name.as_str());
                Some(value!({
                    "reference": crate::catalog::reference(&held.catalog, EntityKind::Track, track.id)?,
                    "title": track.title,
                    "artist": artist,
                    "album": release.map(|release| release.title.as_str()),
                    "duration_ms": track.duration_ms,
                    "recording_id": row.recording,
                    "acoustid_recording_id": row.disagrees,
                }))
            })
            .collect();
        let answer = value!({
            "offset": page.offset,
            "size": PAGE,
            "total": survey.candidates.len(),
            "sent": survey.sent,
            "known": survey.known,
            "no_fingerprint": survey.no_fingerprint,
            "no_recording": survey.no_recording,
            "shared_source": survey.shared_source,
            "items": items,
        });
        admission(state, &access)?;
        Ok(answer)
    })
    .await
}

/// Both keys, or which one is missing. AcoustID accepts no anonymous contribution.
fn keys(given: Option<FetchServiceKeys>) -> Result<Keys, ApiError> {
    let given = given.unwrap_or_default();
    if !given.valid() || given.fanarttv.is_some() {
        return Err(refused("invalid AcoustID credentials"));
    }
    let missing = |code, message| error(StatusCode::BAD_REQUEST, code, message);
    Ok(Keys {
        application: given.acoustid.or_else(acoustid::key).ok_or_else(|| {
            missing(
                "acoustid_key_required",
                "an AcoustID application key is required",
            )
        })?,
        user: given
            .acoustid_user
            .or_else(acoustid::user_key)
            .ok_or_else(|| {
                missing(
                    "acoustid_user_key_required",
                    "contributing requires an AcoustID user key",
                )
            })?,
    })
}

async fn contribute(
    State(state): State<ApiState>,
    request: Request,
) -> Result<Json<Value>, ApiError> {
    let access = access(&state, &request)?;
    personal::no_query(&request)?;
    let input: Contribution = personal::json_body(request).await?;
    let unique: std::collections::HashSet<_> = input.references.iter().collect();
    if input.references.is_empty()
        || input.references.len() > MAX_BATCH
        || unique.len() != input.references.len()
        || input
            .references
            .iter()
            .any(|token| token.len() > MAX_REFERENCE_BYTES)
    {
        return Err(refused("choose between 1 and 10 different tracks"));
    }
    let keys = keys(input.service_keys)?;
    let permit = SUBMISSIONS.try_acquire().map_err(|_| inspection::busy())?;
    inspection::inspect(state, move |state| {
        let _permit = permit;
        admission(state, &access)?;
        let program = fingerprint::find().ok_or_else(|| {
            error(
                StatusCode::BAD_REQUEST,
                "acoustid_fpcalc_required",
                fingerprint::missing(),
            )
        })?;
        let current = || admission(state, &access);
        send(
            state,
            &access,
            &input.references,
            &mut |path| {
                fingerprint::of_first_seconds(
                    &program,
                    path,
                    submission::FINGERPRINT_SECONDS,
                    FILE_TIMEOUT,
                    || current().map_err(|_| "account changed".into()),
                )
            },
            &mut |fields| {
                let fields: Vec<_> = fields
                    .iter()
                    .map(|(name, value)| (name.as_str(), value.as_str()))
                    .collect();
                state
                    .tag_musicbrainz
                    .0
                    .lock()
                    .map_err(|_| http::Error::Network("provider busy".into()))?
                    .post_form_json_accepting(
                        submission::WEB_SERVICE,
                        &fields,
                        &[
                            ("Acoustid-App-Key", &keys.application),
                            ("Acoustid-User-Key", &keys.user),
                        ],
                        &[400, 401, 403],
                    )
                    .map(|body| (200, body))
            },
        )
    })
    .await
}

type Measure<'a> = dyn FnMut(&std::path::Path) -> Result<Fingerprint, String> + 'a;
type Post<'a> =
    dyn FnMut(&[(String, String)]) -> Result<(u16, aede_core::json::Json), http::Error> + 'a;

/// Measure, send and record one batch. A track is recorded only when the service took it in.
fn send(
    state: &ApiState,
    access: &Access,
    references: &[String],
    measure: &mut Measure<'_>,
    post: &mut Post<'_>,
) -> Result<Value, ApiError> {
    let mut ledger = ledger(state)?;
    // The catalogue is read from disk so that the store lock is free during the measurements.
    let held = held_read(state, access)?;
    let (catalog, sources) = (held.catalog, held.sources);
    drop(held._lock);
    let survey: Survey = submission::survey(&catalog, &sources, &ledger);
    let offered: BTreeMap<Id, _> = survey
        .candidates
        .iter()
        .map(|row| (row.track, row))
        .collect();
    let mut answers = vec!["unavailable"; references.len()];
    let mut batch = Vec::new();
    let mut fields = Vec::new();
    for (at, token) in references.iter().enumerate() {
        let candidate = EntityRef::parse_token(token)
            .filter(|reference| reference.kind == EntityKind::Track)
            .and_then(|reference| reference.resolve(&catalog))
            .and_then(|id| offered.get(&id));
        let Some(candidate) = candidate else { continue };
        let Some(reference) = EntityRef::of(&catalog, EntityKind::Track, candidate.track) else {
            continue;
        };
        let Ok(source) = crate::playback_api::source_from_catalog(&catalog, &reference) else {
            answers[at] = "file_changed";
            continue;
        };
        let Some(revision) = watched_revision(&catalog, &source) else {
            answers[at] = "file_changed";
            continue;
        };
        let measured = measure(&source.path);
        admission(state, access)?;
        match measured {
            Ok(measured) => {
                batch.push((at, candidate, measured, source, revision));
            }
            Err(_) => answers[at] = "unreadable",
        }
    }
    let batch: Vec<_> = batch
        .into_iter()
        .filter_map(|(at, candidate, measured, source, revision)| {
            if watched_revision(&catalog, &source) == Some(revision) {
                fields.push((candidate.recording.clone(), measured));
                Some((at, candidate.key.clone()))
            } else {
                answers[at] = "file_changed";
                None
            }
        })
        .collect();
    if !batch.is_empty() {
        admission(state, access)?;
        let (status, answer) = post(&submission::fields(&fields)).map_err(unanswered)?;
        let numbers = submission::accepted(status, &answer, batch.len()).map_err(declined)?;
        let now = aede_core::clock::now_seconds();
        for ((at, key), number) in batch.into_iter().zip(numbers) {
            answers[at] = if let Some(submission) = number {
                ledger.sent.push(Sent {
                    key,
                    submission,
                    at: now,
                });
                "accepted"
            } else {
                "refused"
            };
        }
        ledger
            .save(&submission::ledger_path(&state.data_dir))
            .map_err(|_| {
                error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "acoustid_ledger_not_saved",
                    "AcoustID accepted the tracks, but this could not be recorded",
                )
            })?;
    }
    let items: Vec<_> = references
        .iter()
        .zip(answers)
        .map(|(reference, status)| value!({"reference": reference, "status": status}))
        .collect();
    Ok(value!({"items": items}))
}

fn watched_revision(
    catalog: &Catalog,
    source: &crate::playback_api::TrackSource,
) -> Option<String> {
    let metadata = crate::playback_api::validated_source_metadata(source).ok()?;
    let path = source.path.canonicalize().ok()?;
    if !catalog
        .roots
        .iter()
        .filter_map(|root| std::fs::canonicalize(root).ok())
        .any(|root| path != root && path.starts_with(root))
    {
        return None;
    }
    Some(aede_audio::loudness::file_revision(&metadata))
}

/// Without an answer nobody knows whether the tracks arrived, so they stay on offer.
fn unanswered(failure: http::Error) -> ApiError {
    match failure {
        http::Error::RateLimited | http::Error::Status(429) => declined(Refusal::TooManyRequests),
        _ => error(
            StatusCode::BAD_GATEWAY,
            "acoustid_unavailable",
            "AcoustID did not answer; nothing was recorded as sent",
        ),
    }
}

fn declined(refusal: Refusal) -> ApiError {
    let refused = |code, message: &str| error(StatusCode::BAD_REQUEST, code, message);
    match refusal {
        Refusal::ApplicationKey => refused(
            "acoustid_key_refused",
            "AcoustID refused the application key",
        ),
        Refusal::UserKey => refused("acoustid_user_key_refused", "AcoustID refused the user key"),
        // Not 429: the client must not repeat a contribution on its own.
        Refusal::TooManyRequests => error(
            StatusCode::BAD_GATEWAY,
            "acoustid_rate_limited",
            "AcoustID asks to wait before sending more",
        ),
        // The service's own words could repeat a credential, so they are not passed on.
        Refusal::Provider(_) => refused("acoustid_refused", "AcoustID refused the contribution"),
        Refusal::Malformed => error(
            StatusCode::BAD_GATEWAY,
            "acoustid_response",
            "AcoustID returned an unreadable answer; nothing was recorded as sent",
        ),
    }
}

#[cfg(test)]
#[path = "library_tools_acoustid_tests.rs"]
mod tests;
