//! Read stored source claims and maintain administrator-owned display preferences.
#[cfg(test)]
#[path = "catalogue_evidence_tests.rs"]
mod tests;

use super::*;
use aede_core::clock;
use aede_core::sources::{
    self, ArtistFacts, Confidence, Facts, ReviewDecision, SourceRecord, Sources,
};
use axum::routing::put;
use serde_json::{Value, json};

pub(super) fn routes(admin: bool) -> Router<ApiState> {
    let routes = Router::new().route("/api/v1/provenance", get(provenance));
    if admin {
        routes.route("/api/admin/v1/artist-display", put(save_artist))
    } else {
        routes
    }
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct ArtistDisplay {
    pub(super) sort_name: String,
    pub(super) aliases: Vec<String>,
}

pub(super) fn artist_display(
    artist: &aede_core::model::Artist,
    reference: &EntityRef,
    held: &Sources,
) -> ArtistDisplay {
    let (sort_name, aliases) = held.artist_display(reference, artist);
    ArtistDisplay {
        sort_name: sort_name.to_owned(),
        aliases: aliases.to_vec(),
    }
}

fn resolve(catalog: &Catalog, token: &str) -> Result<(EntityRef, Id), ApiError> {
    bounded_text(token, "ref", MAX_REFERENCE_BYTES)?;
    let requested = EntityRef::parse_token(token)
        .filter(|reference| !reference.key.trim().is_empty())
        .ok_or_else(|| invalid_query("invalid catalogue reference"))?;
    let id = requested.resolve(catalog).ok_or_else(|| {
        error(
            StatusCode::NOT_FOUND,
            "entity_not_found",
            "no entity matches this reference in the current catalog",
        )
    })?;
    let canonical = EntityRef::of(catalog, requested.kind, id).ok_or_else(unavailable)?;
    Ok((canonical, id))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    #[serde(rename = "ref")]
    reference: String,
}

async fn provenance(
    State(state): State<ApiState>,
    query: Result<Query<Selection>, QueryRejection>,
    request: Request,
) -> Result<Json<Value>, ApiError> {
    let Query(query) = query.map_err(|failure| invalid_query(failure.body_text()))?;
    personal::empty_body(&personal::body(request).await?)?;
    inspection::inspect(state, move |state| {
        let guard = state.catalog.blocking_read();
        let catalog = guard.as_ref().ok_or_else(unavailable)?;
        let (reference, id) = resolve(catalog, &query.reference)?;
        let held = inspection::held_sources(state)?;
        let mut records: Vec<_> = held
            .records
            .iter()
            .filter(|record| {
                record.facts.kind() == reference.kind
                    && (record.key == reference.key || record.entity().resolve(catalog) == Some(id))
            })
            .collect();
        records.sort_by(|a, b| {
            b.fetched_at
                .cmp(&a.fetched_at)
                .then_with(|| a.source.cmp(&b.source))
                .then_with(|| (b.key == reference.key).cmp(&(a.key == reference.key)))
                .then_with(|| a.key.cmp(&b.key))
        });
        let mut seen = std::collections::BTreeSet::new();
        records.retain(|&record| seen.insert(record.source.as_str()));
        let total = records.len();
        let hide_details = parental::filters_catalogue(state);
        let observations = records
            .into_iter()
            .take(32)
            .map(|record| observation(catalog, &held, record, hide_details))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(json!({
            "reference": query.reference,
            "total": total,
            "records": observations,
        }))
    })
    .await
}

fn observation(
    catalog: &Catalog,
    held: &Sources,
    record: &SourceRecord,
    hide_details: bool,
) -> Result<Value, ApiError> {
    let serialised = sources::to_json(&Sources {
        records: vec![record.clone()],
        ..Sources::default()
    });
    let mut row: Value =
        serde_json::from_str(&serialised.to_string_compact()).map_err(|_| unavailable())?;
    let mut row = row["records"][0].take();
    row.as_object_mut()
        .ok_or_else(unavailable)?
        .remove("entity");
    row["trusted"] = json!(held.is_trusted(catalog, record));
    row["review"] = json!(held.review_for(record).map(|review| match review.decision {
        ReviewDecision::Accepted => "accepted",
        ReviewDecision::Rejected => "rejected",
    }));
    row["identity_conflict"] = json!(held.contradicts_linked_identity(catalog, record));
    // Source facts and proposed identities can name artists outside the projected graph.
    if hide_details {
        row["source_id"] = Value::Null;
        row["local_mbid"] = Value::Null;
        row["differences"] = json!([]);
        row["facts"] = json!({});
        row["facts_truncated"] = json!(false);
        row["details_withheld"] = json!(true);
        return Ok(row);
    }
    row["local_mbid"] = json!(record.local_musicbrainz_id(catalog));
    let mut differences = Vec::new();
    if let Facts::Track(facts) = &record.facts
        && let Some(track) = record
            .entity()
            .resolve(catalog)
            .and_then(|id| catalog.track(id))
    {
        for (field, theirs, local) in [
            ("title", facts.title.as_deref(), Some(track.title.as_str())),
            (
                "album",
                facts.album.as_deref(),
                track
                    .release_id
                    .and_then(|id| catalog.release(id))
                    .map(|album| album.title.as_str()),
            ),
        ] {
            if let Some(theirs) = theirs
                && let sources::Verdict::Differs { theirs, yours } = sources::verdict(theirs, local)
            {
                differences.push(json!({"field":field,"source":theirs,"local":yours}));
            }
        }
    }
    row["differences"] = json!(differences);
    let mut budget = 32_000;
    row["facts_truncated"] = json!(bound_facts(&mut row["facts"], &mut budget));
    Ok(row)
}

fn bound_facts(value: &mut Value, budget: &mut usize) -> bool {
    if *budget == 0 {
        *value = Value::Null;
        return true;
    }
    *budget = budget.saturating_sub(16);
    match value {
        Value::String(text) if text.len() > *budget => {
            let mut end = *budget;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text.truncate(end);
            *budget = 0;
            true
        }
        Value::String(text) => {
            *budget -= text.len();
            false
        }
        Value::Array(items) => {
            let mut truncated = false;
            let length = items.len();
            for index in 0..length {
                if *budget == 0 {
                    items.truncate(index);
                    return true;
                }
                truncated |= bound_facts(&mut items[index], budget);
            }
            truncated
        }
        Value::Object(items) => {
            let mut truncated = false;
            items.retain(|key, value| {
                if key.len() >= *budget {
                    truncated = true;
                    return false;
                }
                *budget -= key.len();
                truncated |= bound_facts(value, budget);
                true
            });
            truncated
        }
        _ => false,
    }
}

pub(super) fn acoustic(
    catalog: &Catalog,
    held: &Sources,
    reference: &EntityRef,
    id: Id,
    hide_details: bool,
) -> Option<Value> {
    let track = catalog.track(id)?;
    if track.sacd.is_some() || track.image_member.is_some() {
        return None;
    }
    let file = catalog.file(track.file_id)?;
    let fingerprint = file
        .fingerprint
        .as_ref()
        .filter(|value| value.data.len() <= 65_536);
    let record = held
        .get(reference, aede_core::acoustid::SOURCE)
        .filter(|_| !hide_details);
    let acoustid = record.and_then(|record| {
        let Facts::Track(facts) = &record.facts else {
            return None;
        };
        let stale = match (fingerprint, facts.acoustid_query.as_deref()) {
            (None, _) => true,
            (Some(current), Some(query)) => {
                query != aede_core::acoustid::query_key(&current.data, current.seconds)
            }
            (Some(_), None) => file.mtime > record.fetched_at,
        };
        Some(json!({
            "recording": facts.recording, "score": facts.score, "title": facts.title,
            "artists": facts.artists, "album": facts.album, "fetched_at": record.fetched_at,
            "stale": stale,
        }))
    });
    (fingerprint.is_some() || acoustid.is_some()).then(|| json!({
        "fingerprint": fingerprint.map(|value| json!({"data":value.data,"seconds":value.seconds})),
        "acoustid": acoustid,
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ArtistChange {
    reference: String,
    #[serde(deserialize_with = "jobs::object")]
    expected: ArtistDisplay,
    #[serde(deserialize_with = "jobs::object")]
    value: ArtistDisplay,
}

async fn save_artist(
    State(state): State<ApiState>,
    request: Request,
) -> Result<Json<ArtistDisplay>, ApiError> {
    require_admin(&state, &request)?;
    personal::no_query(&request)?;
    let principal = request.extensions().get::<auth::Principal>().cloned();
    let mut input: ArtistChange = personal::json_body(request).await?;
    let mut seen = std::collections::BTreeSet::new();
    input.value.sort_name = input.value.sort_name.trim().to_owned();
    bounded_text(&input.value.sort_name, "sort_name", 256)?;
    if input.value.sort_name.is_empty() || input.value.aliases.len() > 32 {
        return Err(invalid_query("invalid artist display names"));
    }
    for alias in &mut input.value.aliases {
        *alias = alias.trim().to_owned();
        bounded_text(alias, "alias", 256)?;
        let key = text::normalize(alias);
        if key.is_empty() || !seen.insert(key) {
            return Err(invalid_query("empty or duplicate artist alias"));
        }
    }
    inspection::inspect(state, move |state| {
        let _lock = StoreLock::try_acquire(&state.data_dir).map_err(|_| inspection::busy())?;
        if let Some(principal) = &principal {
            auth::recheck(state, principal)?;
        }
        let catalog = store::load(&store::catalog_path(&state.data_dir))
            .map_err(|_| unavailable())?
            .ok_or_else(unavailable)?;
        let (reference, id) = resolve(&catalog, &input.reference)?;
        let artist = catalog
            .artist(id)
            .filter(|_| reference.kind == EntityKind::Artist)
            .ok_or_else(|| invalid_query("provide an artist reference"))?;
        let path = sources::sources_path(&state.data_dir);
        #[cfg(all(test, unix))]
        state.source_read_pause.before_read();
        let mut held = sources::load_all(&path)
            .map_err(|_| unavailable())?
            .unwrap_or_default();
        if artist_display(artist, &reference, &held) != input.expected {
            return Err(error(
                StatusCode::CONFLICT,
                "artist_display_changed",
                "artist display names changed; reload before saving",
            ));
        }
        held.set(SourceRecord {
            key: reference.key,
            source: sources::ARTIST_DISPLAY.into(),
            source_id: None,
            fetched_at: clock::now_seconds(),
            confidence: Confidence::Identified,
            facts: Facts::Artist(ArtistFacts {
                sort_name: Some(input.value.sort_name.clone()),
                aliases: input.value.aliases.clone(),
                ..ArtistFacts::default()
            }),
        });
        if let Some(principal) = &principal {
            auth::recheck(state, principal)?;
        }
        sources::save(&held, &path).map_err(|_| unavailable())?;
        Ok(input.value)
    })
    .await
}
