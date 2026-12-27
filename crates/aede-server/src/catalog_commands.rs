//! CLI-shaped navigation over the catalog, without executing command-line code.

#[cfg(test)]
#[path = "artist_report_tests.rs"]
mod artist_report_tests;

use std::collections::{BTreeMap, BTreeSet};

use aede_core::sources::{self, Confidence, Facts, Sources};
use axum::routing::MethodRouter;

use super::*;

#[path = "catalog_credit_artists.rs"]
mod credit_artists;

#[path = "catalog_music_entities.rs"]
pub(super) mod music_entities;

#[path = "catalog_music_links.rs"]
mod music_links;

#[path = "catalog_credits.rs"]
mod credits;

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct SelectionQuery {
    #[serde(rename = "ref")]
    reference: Option<String>,
    name: Option<String>,
    metadata_only: Option<bool>,
    full_relations: Option<bool>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct BrowseQuery {
    offset: Option<String>,
    limit: Option<String>,
    q: Option<String>,
    name: Option<String>,
    sort: Option<String>,
    order: Option<String>,
    artist: Option<String>,
    year: Option<String>,
    genre: Option<String>,
    label: Option<String>,
    mbid: Option<String>,
}

#[derive(Serialize)]
struct NavigationDetail {
    #[serde(flatten)]
    entity: EntityDetail,
    #[serde(skip_serializing_if = "Option::is_none")]
    origin: Option<ArtistOrigin>,
    #[serde(skip_serializing_if = "Option::is_none")]
    activity: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    biography: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    logo: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    logo_origin: Option<aede_core::label_logo::Origin>,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    track_credits: Option<credits::TrackCredits>,
    #[serde(skip_serializing_if = "Option::is_none")]
    edition: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    memberships: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    credit_contributions: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    track_versions: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    acoustic_identity: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    audio_features: Option<aede_moods::Features>,
    #[serde(skip_serializing_if = "Option::is_none")]
    artist_display_editable: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    portrait: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    relations_complete: Option<bool>,
}

#[derive(Serialize)]
pub(super) struct ArtistOrigin {
    status: &'static str,
    pub(super) country_code: Option<String>,
    pub(super) area: Option<String>,
    message: Option<&'static str>,
    attribution: Option<OriginAttribution>,
}

#[derive(Serialize)]
struct OriginAttribution {
    source: String,
    source_id: Option<String>,
    fetched_at: u64,
    confidence: &'static str,
    match_score: Option<u8>,
    trusted: bool,
}

#[derive(Serialize)]
struct FromResponse {
    reference: String,
    name: String,
    origin: ArtistOrigin,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum BrowseItem {
    Genre {
        reference: String,
        name: String,
        release_count: usize,
        track_count: usize,
    },
    Label {
        reference: String,
        name: String,
        mbid: Option<String>,
        release_count: usize,
        logo: bool,
    },
    Work {
        reference: String,
        title: String,
        mbid: String,
        recording_count: usize,
    },
    ReleaseGroup {
        reference: String,
        title: String,
        mbid: String,
        release_count: usize,
    },
}

pub(super) fn routes() -> Router<ApiState> {
    Router::new()
        .route("/api/v1/albums", get(albums))
        .route("/api/v1/music", get(music_entities::detail))
        .route("/api/v1/relations", get(music_entities::relations::detail))
        .route("/api/v1/album", detail_route(EntityKind::Release))
        .route("/api/v1/track", detail_route(EntityKind::Track))
        .route("/api/v1/artist", detail_route(EntityKind::Artist))
        .route("/api/v1/from", get(artist_from))
        .route("/api/v1/genres", browse_route(EntityKind::Genre))
        .route("/api/v1/genre", detail_route(EntityKind::Genre))
        .route("/api/v1/labels", browse_route(EntityKind::Label))
        .route("/api/v1/label", detail_route(EntityKind::Label))
        .route("/api/v1/works", browse_route(EntityKind::Work))
        .route("/api/v1/work", detail_route(EntityKind::Work))
        .route(
            "/api/v1/release-groups",
            browse_route(EntityKind::ReleaseGroup),
        )
        .route(
            "/api/v1/release-group",
            detail_route(EntityKind::ReleaseGroup),
        )
        .route("/api/v1/recording", detail_route(EntityKind::Recording))
}

fn detail_route(kind: EntityKind) -> MethodRouter<ApiState> {
    get(move |state, query, headers| detail(state, query, kind, headers))
}

fn browse_route(kind: EntityKind) -> MethodRouter<ApiState> {
    get(move |state, query| browse(state, query, kind))
}

fn selection(
    query: Result<Query<SelectionQuery>, QueryRejection>,
) -> Result<SelectionQuery, ApiError> {
    let Query(query) = query.map_err(|rejection| invalid_query(rejection.body_text()))?;
    if let Some(value) = &query.name {
        bounded_text(value, "name", MAX_SEARCH_TEXT_BYTES)?;
    }
    if let Some(value) = &query.reference {
        bounded_text(value, "ref", MAX_REFERENCE_BYTES)?;
    }
    if query.reference.is_some() == query.name.is_some() {
        return Err(invalid_query("provide exactly one of ref or name"));
    }
    if query
        .name
        .as_deref()
        .is_some_and(|name| name.trim().is_empty())
    {
        return Err(invalid_query("name must contain searchable text"));
    }
    Ok(query)
}

pub(super) fn entity_name(catalog: &Catalog, kind: EntityKind, id: Id) -> Option<&str> {
    match kind {
        EntityKind::Artist => catalog.artist(id).map(|row| row.name.as_str()),
        EntityKind::Release => catalog.release(id).map(|row| row.title.as_str()),
        EntityKind::Track => catalog.track(id).map(|row| row.title.as_str()),
        EntityKind::Recording => catalog.recording(id).map(|row| row.title.as_str()),
        EntityKind::Work => catalog.work(id).map(|row| row.title.as_str()),
        EntityKind::ReleaseGroup => catalog.release_group(id).map(|row| row.title.as_str()),
        EntityKind::Label => catalog.label(id).map(|row| row.name.as_str()),
        EntityKind::Genre => catalog.genre(id).map(|row| row.name.as_str()),
    }
}

fn entity_mbid(catalog: &Catalog, kind: EntityKind, id: Id) -> Option<&str> {
    match kind {
        EntityKind::Artist => catalog.artist(id).and_then(|row| row.mbid.as_deref()),
        EntityKind::Release => catalog.release(id).and_then(|row| row.mbid.as_deref()),
        EntityKind::Track => catalog.track(id).and_then(|row| row.mbid.as_deref()),
        EntityKind::Recording => catalog.recording(id).and_then(|row| row.mbid.as_deref()),
        EntityKind::Work => catalog.work(id).map(|row| row.mbid.as_str()),
        EntityKind::ReleaseGroup => catalog.release_group(id).map(|row| row.mbid.as_str()),
        EntityKind::Label => catalog.label(id).and_then(|row| row.mbid.as_deref()),
        EntityKind::Genre => None,
    }
}

fn named_ids(catalog: &Catalog, kind: EntityKind, name: &str) -> Vec<Id> {
    let Some(search) = text::SearchText::new(name) else {
        return Vec::new();
    };
    let literal = matches!(search, text::SearchText::Literal(_));
    let title_matches = |key: &str, title: &str| {
        if literal {
            search.matches_exactly(title)
        } else {
            key == search.needle()
        }
    };
    let mut found: Vec<Id> = match kind {
        EntityKind::Artist => {
            let mut found: Vec<_> = catalog
                .find_artists(name)
                .0
                .iter()
                .map(|row| row.id)
                .collect();
            found.extend(
                catalog
                    .artists
                    .iter()
                    .filter(|row| {
                        (literal && !row.key.is_empty() && search.matches_exactly(&row.name))
                            || row.aliases.iter().any(|alias| search.occurs_in(alias))
                    })
                    .map(|row| row.id),
            );
            found.sort_unstable();
            found.dedup();
            found
        }
        EntityKind::Release => catalog
            .find_releases(name)
            .0
            .iter()
            .map(|row| row.id)
            .collect(),
        EntityKind::Track => catalog
            .find_tracks(name)
            .0
            .iter()
            .map(|row| row.id)
            .collect(),
        EntityKind::Recording => catalog
            .find_recordings(name)
            .iter()
            .map(|row| row.id)
            .collect(),
        EntityKind::Work => catalog.find_works(name).iter().map(|row| row.id).collect(),
        EntityKind::ReleaseGroup => catalog
            .find_release_groups(name)
            .iter()
            .map(|row| row.id)
            .collect(),
        EntityKind::Label => catalog
            .find_labels(name)
            .0
            .iter()
            .map(|row| row.id)
            .collect(),
        EntityKind::Genre => catalog
            .find_genres(name)
            .0
            .iter()
            .map(|row| row.id)
            .collect(),
    };
    // The CLI's graph finders prefer an exact identifier. The HTTP `name`
    // selector still reports a collision with an exact title as ambiguous.
    if matches!(
        kind,
        EntityKind::Recording | EntityKind::Work | EntityKind::ReleaseGroup
    ) && found.iter().any(|&id| {
        entity_mbid(catalog, kind, id)
            .is_some_and(|mbid| aede_core::musicbrainz::same_id(mbid, name))
    }) {
        match kind {
            EntityKind::Recording => found.extend(
                catalog
                    .recordings
                    .iter()
                    .filter(|row| title_matches(&row.key, &row.title))
                    .map(|row| row.id),
            ),
            EntityKind::Work => found.extend(
                catalog
                    .works
                    .iter()
                    .filter(|row| title_matches(&row.key, &row.title))
                    .map(|row| row.id),
            ),
            EntityKind::ReleaseGroup => found.extend(
                catalog
                    .release_groups
                    .iter()
                    .filter(|row| title_matches(&row.key, &row.title))
                    .map(|row| row.id),
            ),
            _ => {}
        }
        found.sort_unstable();
        found.dedup();
    }
    // The core finders for recordings/works/groups include partial matches.
    // Singular navigation narrows to exact names or identifiers before ambiguity.
    let exact: Vec<_> = found
        .iter()
        .copied()
        .filter(|&id| {
            entity_mbid(catalog, kind, id)
                .is_some_and(|mbid| aede_core::musicbrainz::same_id(mbid, name))
                || entity_name(catalog, kind, id).is_some_and(|name| search.matches_exactly(name))
                || (kind == EntityKind::Artist
                    && catalog.artist(id).is_some_and(|row| {
                        row.aliases
                            .iter()
                            .any(|alias| search.matches_exactly(alias))
                    }))
        })
        .collect();
    if !exact.is_empty() {
        found = exact;
    }
    found
}

pub(super) fn ambiguous_musicbrainz_identity(
    catalog: &Catalog,
    reference: &EntityRef,
) -> Option<ApiError> {
    let matching = match reference.kind {
        EntityKind::Recording => catalog
            .recordings
            .iter()
            .filter(|recording| {
                recording
                    .mbid
                    .as_deref()
                    .is_some_and(|mbid| aede_core::musicbrainz::same_id(mbid, &reference.key))
            })
            .take(2)
            .count(),
        EntityKind::Work => catalog
            .works
            .iter()
            .filter(|work| aede_core::musicbrainz::same_id(&work.mbid, &reference.key))
            .take(2)
            .count(),
        EntityKind::ReleaseGroup => catalog
            .release_groups
            .iter()
            .filter(|group| aede_core::musicbrainz::same_id(&group.mbid, &reference.key))
            .take(2)
            .count(),
        _ => return None,
    };
    (matching > 1).then(|| {
        error(
            StatusCode::CONFLICT,
            "ambiguous_entity",
            "this identity matches several local catalogue rows; run aede scan to rebuild the catalogue",
        )
    })
}

fn resolve_selection(
    catalog: &Catalog,
    query: &SelectionQuery,
    kind: EntityKind,
) -> Result<EntityRef, ApiError> {
    if let Some(token) = &query.reference {
        let requested = selected_reference(token, kind)?;
        let id = requested.resolve(catalog).ok_or_else(|| {
            ambiguous_musicbrainz_identity(catalog, &requested).unwrap_or_else(|| {
                error(
                    StatusCode::NOT_FOUND,
                    "entity_not_found",
                    "no entity matches this reference",
                )
            })
        })?;
        // Source attribution is stored under the catalog's canonical key;
        // an accepted alternate reference must not hide an existing claim.
        return EntityRef::of(catalog, kind, id).ok_or_else(unavailable);
    }
    let name = query
        .name
        .as_deref()
        .ok_or_else(|| invalid_query("provide ref or name"))?;
    let found = named_ids(catalog, kind, name);
    match found.as_slice() {
        [] => Err(error(
            StatusCode::NOT_FOUND,
            "entity_not_found",
            format!("no {} matches this name", kind.as_str()),
        )),
        [id] => {
            let reference = EntityRef::of(catalog, kind, *id).ok_or_else(unavailable)?;
            // Recording references already verify that they resolve to their own row.
            if kind != EntityKind::Recording
                && let Some(error) = ambiguous_musicbrainz_identity(catalog, &reference)
            {
                return Err(error);
            }
            Ok(reference)
        }
        _ => {
            let candidates = found
                .iter()
                .take(MAX_LIMIT)
                .map(|&id| {
                    let reference = EntityRef::of(catalog, kind, id).ok_or_else(unavailable)?;
                    if kind != EntityKind::Recording
                        && let Some(error) = ambiguous_musicbrainz_identity(catalog, &reference)
                    {
                        return Err(error);
                    }
                    Ok(EntityCandidate {
                        reference: reference.to_token(),
                        name: entity_name(catalog, kind, id)
                            .ok_or_else(unavailable)?
                            .to_string(),
                    })
                })
                .collect::<Result<_, ApiError>>()?;
            Err(error(
                StatusCode::CONFLICT,
                "ambiguous_entity",
                format!(
                    "{} entities match; select one by ref (up to {MAX_LIMIT} candidates shown)",
                    found.len()
                ),
            )
            .with_candidates(candidates))
        }
    }
}

fn selected_reference(token: &str, kind: EntityKind) -> Result<EntityRef, ApiError> {
    EntityRef::parse_token(token)
        .filter(|reference| reference.kind == kind && !reference.key.trim().is_empty())
        .ok_or_else(|| {
            error(
                StatusCode::BAD_REQUEST,
                "invalid_reference",
                format!("ref must name a {}", kind.as_str()),
            )
        })
}

pub(super) fn artist_origin(
    catalog: &Catalog,
    requested: &EntityRef,
    sources: &Sources,
) -> ArtistOrigin {
    let claim = || {
        let artist = catalog.artist(requested.resolve(catalog)?)?;
        let record = aede_core::places::musicbrainz_artist_claim(catalog, sources, requested)?;
        Some((artist, record))
    };
    artist_origin_from_record(catalog, sources, claim())
}

pub(super) fn artist_origin_from_record(
    catalog: &Catalog,
    sources: &Sources,
    claim: Option<(&aede_core::model::Artist, &aede_core::sources::SourceRecord)>,
) -> ArtistOrigin {
    let mut origin = ArtistOrigin {
        status: "unknown",
        country_code: None,
        area: None,
        message: Some(
            "No MusicBrainz information has been fetched for this artist; GET never fetches it automatically.",
        ),
        attribution: None,
    };
    let Some((artist, record)) = claim else {
        return origin;
    };
    let trusted = aede_core::places::artist_claim_is_trusted(catalog, sources, artist, record);
    origin.attribution = Some(OriginAttribution {
        source: record.source.clone(),
        source_id: record.source_id.clone(),
        fetched_at: record.fetched_at,
        confidence: match record.confidence {
            Confidence::Identified => "identified",
            Confidence::Matched(_) => "matched",
        },
        match_score: match record.confidence {
            Confidence::Identified => None,
            Confidence::Matched(score) => Some(score),
        },
        trusted,
    });
    if !trusted {
        origin.message = Some(
            "Fetched artist identity is not trusted; its origin is not used as an established fact.",
        );
        return origin;
    }
    if let Facts::Artist(facts) = &record.facts {
        let (area, code) = aede_core::places::artist_origin(facts);
        origin.area = area.map(str::to_owned);
        origin.country_code = code;
    }
    if origin.area.is_some() || origin.country_code.is_some() {
        origin.status = "known";
        origin.message = None;
    } else {
        origin.message =
            Some("MusicBrainz was queried but supplied no country or area for this artist.");
    }
    origin
}

/// Project the source's explicit life-span answer; no missing date or local release implies activity.
pub(super) fn artist_activity(
    catalog: &Catalog,
    requested: &EntityRef,
    sources: &Sources,
) -> Option<serde_json::Value> {
    let artist = catalog.artist(requested.resolve(catalog)?)?;
    let record = aede_core::places::musicbrainz_artist_claim(catalog, sources, requested)?;
    artist_activity_from_record(catalog, sources, artist, record)
}

pub(super) fn artist_activity_from_record(
    catalog: &Catalog,
    sources: &Sources,
    artist: &aede_core::model::Artist,
    record: &aede_core::sources::SourceRecord,
) -> Option<serde_json::Value> {
    if !aede_core::places::artist_claim_is_trusted(catalog, sources, artist, record) {
        return None;
    }
    let Facts::Artist(facts) = &record.facts else {
        return None;
    };
    Some(
        serde_json::json!({"active":facts.active,"kind":facts.kind,"began":facts.began,"ended":facts.ended,"homepage":facts.homepage,"source":record.source,"source_id":record.source_id,"fetched_at":record.fetched_at}),
    )
}

fn label_biography(
    catalog: &Catalog,
    requested: &EntityRef,
    sources: &Sources,
) -> Option<serde_json::Value> {
    // Wikipedia follows the requested language; Discogs retains its original-language fallback.
    let (record, prose) = sources
        .about(requested)
        .filter(|record| sources.is_trusted(catalog, record))
        .filter_map(|record| {
            let Facts::Label(facts) = &record.facts else {
                return None;
            };
            facts
                .summary
                .as_ref()
                .filter(|prose| prose.is_usable())
                .map(|prose| (record, prose))
        })
        .min_by_key(|(record, _)| record.source != aede_core::wikipedia::SOURCE)?;
    Some(
        serde_json::json!({"text":prose.text,"url":prose.url,"lang":prose.lang,"licence":prose.licence,"source":record.source}),
    )
}

async fn detail(
    State(state): State<ApiState>,
    query: Result<Query<SelectionQuery>, QueryRejection>,
    kind: EntityKind,
    headers: HeaderMap,
) -> Result<Json<NavigationDetail>, ApiError> {
    let query = selection(query)?;
    if query.metadata_only.is_some() && kind != EntityKind::Label {
        return Err(invalid_query("metadata_only applies only to labels"));
    }
    if query.full_relations.is_some() && kind != EntityKind::Artist {
        return Err(invalid_query(
            "full_relations applies only to artist details",
        ));
    }

    let mut preparation = headers.get_all("x-aede-playback-preparation").iter();
    let prepare = match preparation.next() {
        None => false,
        Some(value)
            if value == "1"
                && preparation.next().is_none()
                && kind == EntityKind::Track
                && query.reference.is_some() =>
        {
            true
        }
        _ => {
            return Err(invalid_query(
                "playback preparation requires one track ref and header value 1",
            ));
        }
    };
    let operation = move |state: &ApiState| {
        let projected = if kind == EntityKind::Label {
            runtime::sqlite_page(state, |reader| {
                let labels = match &query.reference {
                    Some(token) => reader.label_metadata(&selected_reference(token, kind)?.key),
                    None => reader.labels(),
                }
                .map_err(runtime::sqlite_read_failed)?;
                if query.metadata_only == Some(true) {
                    return Ok(labels);
                }
                let requested = resolve_selection(&labels, &query, kind)?;
                let id = requested.resolve(&labels).ok_or_else(unavailable)?;
                reader.label(id).map_err(runtime::sqlite_read_failed)
            })?
        } else {
            None
        };
        let guard = state.catalog.blocking_read();
        let catalog = projected
            .as_ref()
            .or(guard.as_ref())
            .ok_or_else(unavailable)?;
        let requested = resolve_selection(catalog, &query, kind)?;
        let sources = if matches!(
            kind,
            EntityKind::Artist | EntityKind::Label | EntityKind::Release
        ) || (kind == EntityKind::Track && !prepare)
        {
            Some(crate::inspection::held_sources(state)?)
        } else {
            None
        };
        let id = requested.resolve(catalog).ok_or_else(unavailable)?;
        let canonical = EntityRef::of(catalog, kind, id).ok_or_else(unavailable)?;
        let full_relations = query.full_relations == Some(true);
        let relation_limit = if full_relations { 4096 } else { 100 };
        let memberships = sources
            .as_ref()
            .filter(|_| kind == EntityKind::Artist)
            .map(|sources| {
                music_links::memberships_limited(catalog, sources, id, relation_limit, false)
            });
        let credit_contributions =
            sources
                .as_ref()
                .filter(|_| kind == EntityKind::Artist)
                .map(|sources| {
                    music_links::contributions_limited(catalog, sources, id, relation_limit)
                });
        if full_relations
            && [
                memberships.as_ref().map(|value| &value["total"]),
                credit_contributions
                    .as_ref()
                    .map(|value| &value["tracks"]["total"]),
                credit_contributions
                    .as_ref()
                    .map(|value| &value["editions"]["total"]),
            ]
            .into_iter()
            .flatten()
            .any(|value| value.as_u64().is_some_and(|total| total > 4096))
        {
            return Err(invalid_query(
                "artist export exceeds 4096 relations per section",
            ));
        }
        let mut entity = entity_detail(catalog, &requested, &state.lyrics_timing)?;
        if let (
            EntityDetail::Artist {
                sort_name, aliases, ..
            },
            Some(artist),
            Some(sources),
        ) = (&mut entity, catalog.artist(id), sources.as_ref())
        {
            let display = catalogue_evidence::artist_display(artist, &canonical, sources);
            *sort_name = display.sort_name;
            *aliases = display.aliases;
        }
        Ok(NavigationDetail {
            entity,
            audio_features: if kind == EntityKind::Track && !prepare {
                crate::audio_features::track_record(state, catalog, id)
            } else {
                None
            },
            acoustic_identity: sources
                .as_ref()
                .filter(|_| kind == EntityKind::Track)
                .and_then(|sources| {
                    catalogue_evidence::acoustic(
                        catalog,
                        sources,
                        &canonical,
                        id,
                        parental::filters_catalogue(state),
                    )
                }),
            artist_display_editable: (kind == EntityKind::Artist).then_some(state.admin.is_some()),
            portrait: sources
                .as_ref()
                .filter(|_| kind == EntityKind::Artist)
                .and_then(|sources| {
                    let artist = catalog.artist(id)?;
                    let mbid = artist
                        .mbid
                        .as_deref()
                        .filter(|id| aede_core::musicbrainz::valid_id(id))
                        .or_else(|| {
                            let record = sources.get(&canonical, sources::MUSICBRAINZ)?;
                            sources
                                .is_trusted(catalog, record)
                                .then_some(record.source_id.as_deref())
                                .flatten()
                                .filter(|id| aede_core::musicbrainz::valid_id(id))
                        })?;
                    Some(contributor_portraits::descriptor(state, mbid))
                }),
            track_credits: sources
                .as_ref()
                .filter(|_| kind == EntityKind::Track && !prepare)
                .map(|sources| credits::for_track(catalog, sources, &requested))
                .transpose()?,
            edition: sources
                .as_ref()
                .filter(|_| kind == EntityKind::Release)
                .map(|sources| credits::edition_with_coverage(catalog, sources, &requested))
                .transpose()?,
            origin: sources
                .as_ref()
                .filter(|_| kind == EntityKind::Artist)
                .map(|sources| artist_origin(catalog, &requested, sources)),
            activity: sources
                .as_ref()
                .filter(|_| kind == EntityKind::Artist)
                .and_then(|sources| artist_activity(catalog, &requested, sources)),
            biography: sources
                .as_ref()
                .filter(|_| kind == EntityKind::Label)
                .and_then(|sources| label_biography(catalog, &requested, sources)),
            memberships,
            credit_contributions,
            relations_complete: full_relations.then_some(true),
            track_versions: sources
                .as_ref()
                .filter(|_| kind == EntityKind::Track && !prepare)
                .map(|sources| music_links::versions(catalog, sources, id))
                .transpose()?,
            logo_origin: (kind == EntityKind::Label)
                .then(|| aede_core::label_logo::origin(&state.data_dir, &requested.key))
                .flatten(),
            logo: (kind == EntityKind::Label).then(|| {
                sources.as_ref().is_some_and(|sources| {
                    requested.resolve(catalog).is_some_and(|id| {
                        crate::artwork::has_label_logo(catalog, sources, id, &state.data_dir)
                    })
                })
            }),
        })
    };
    if prepare {
        let permit = crate::inspection::playback_read_slot(&state)
            .await
            .map_err(|_| crate::inspection::busy())?;
        crate::inspection::inspect_admitted(state, permit, operation).await
    } else {
        crate::inspection::inspect(state, operation).await
    }
}

async fn artist_from(
    State(state): State<ApiState>,
    query: Result<Query<SelectionQuery>, QueryRejection>,
) -> Result<Json<FromResponse>, ApiError> {
    let query = selection(query)?;
    if query.metadata_only.is_some() {
        return Err(invalid_query("metadata_only applies only to labels"));
    }
    if query.full_relations.is_some() {
        return Err(invalid_query(
            "full_relations applies only to artist details",
        ));
    }
    crate::inspection::inspect(state, move |state| {
        let guard = state.catalog.blocking_read();
        let catalog = guard.as_ref().ok_or_else(unavailable)?;
        let requested = resolve_selection(catalog, &query, EntityKind::Artist)?;
        let id = requested.resolve(catalog).ok_or_else(unavailable)?;
        let sources = crate::inspection::held_sources(state)?;
        Ok(FromResponse {
            reference: requested.to_token(),
            name: catalog.artist(id).ok_or_else(unavailable)?.name.clone(),
            origin: artist_origin(catalog, &requested, &sources),
        })
    })
    .await
}

struct BrowseOptions {
    offset: usize,
    limit: usize,
    name: Option<String>,
    sort: String,
    descending: bool,
}

fn browse_options(query: &BrowseQuery, kind: EntityKind) -> Result<BrowseOptions, ApiError> {
    for (field, value) in [
        ("q", &query.q),
        ("name", &query.name),
        ("mbid", &query.mbid),
    ] {
        if let Some(value) = value {
            bounded_text(value, field, MAX_SEARCH_TEXT_BYTES)?;
        }
    }
    for (field, value) in [
        ("artist", &query.artist),
        ("genre", &query.genre),
        ("label", &query.label),
    ] {
        if let Some(value) = value {
            bounded_selector(value, field)?;
        }
    }
    if query.q.is_some() && query.name.is_some() {
        return Err(invalid_query("q and name are aliases; provide only one"));
    }
    if kind != EntityKind::Release
        && (query.artist.is_some()
            || query.year.is_some()
            || query.genre.is_some()
            || query.label.is_some())
    {
        return Err(invalid_query(
            "artist, year, genre and label filters apply only to albums",
        ));
    }
    if kind == EntityKind::Genre && query.mbid.is_some() {
        return Err(invalid_query("genres have no MusicBrainz identifier"));
    }
    let name = query
        .q
        .as_ref()
        .or(query.name.as_ref())
        .map(|name| text::normalize(name));
    if name.as_deref() == Some("") {
        return Err(invalid_query("name must contain searchable text"));
    }
    let (offset, limit) = page_bounds(query.offset.as_deref(), query.limit.as_deref())?;
    let sort = query.sort.as_deref().unwrap_or("catalog");
    if !(matches!(sort, "catalog" | "name" | "title")
        || (sort == "year" && kind == EntityKind::Release)
        || (sort == "albums" && kind == EntityKind::Label))
    {
        return Err(invalid_query(
            "sort must be catalog, name, title, year for albums, or albums for labels",
        ));
    }
    if sort == "title" && matches!(kind, EntityKind::Genre | EntityKind::Label) {
        return Err(invalid_query("use sort=name for genres and labels"));
    }
    let descending = match query.order.as_deref().unwrap_or("asc") {
        "asc" => false,
        "desc" => true,
        _ => return Err(invalid_query("order must be asc or desc")),
    };
    if query.mbid.as_deref() == Some("") {
        return Err(invalid_query("mbid cannot be empty"));
    }
    Ok(BrowseOptions {
        offset,
        limit,
        name,
        sort: sort.to_string(),
        descending,
    })
}

fn album_filter(catalog: &Catalog, query: &BrowseQuery) -> Result<Option<BTreeSet<Id>>, ApiError> {
    let mut filtered: Option<BTreeSet<Id>> = None;
    for (value, kind, name) in [
        (&query.artist, EntityKind::Artist, "artist"),
        (&query.genre, EntityKind::Genre, "genre"),
        (&query.label, EntityKind::Label, "label"),
    ] {
        let Some(value) = value else { continue };
        let entities: BTreeSet<Id> = if EntityRef::parse_token(value).is_some() {
            BTreeSet::from([filter_reference(catalog, value, kind)?])
        } else {
            let value = text::normalize(value);
            if value.is_empty() {
                return Err(invalid_query("filter values cannot be empty"));
            }
            let matches = |candidate: &str| text::normalize(candidate).contains(&value);
            let ids: BTreeSet<_> = match kind {
                EntityKind::Artist => catalog
                    .artists
                    .iter()
                    .filter(|artist| {
                        matches(&artist.name) || artist.aliases.iter().any(|alias| matches(alias))
                    })
                    .map(|artist| artist.id)
                    .collect(),
                EntityKind::Genre => catalog
                    .genres
                    .iter()
                    .filter(|genre| matches(&genre.name))
                    .map(|genre| genre.id)
                    .collect(),
                EntityKind::Label => catalog
                    .labels
                    .iter()
                    .filter(|label| matches(&label.name))
                    .map(|label| label.id)
                    .collect(),
                _ => return Err(invalid_query("unsupported album filter kind")),
            };
            if ids.is_empty() {
                return Err(error(
                    StatusCode::NOT_FOUND,
                    "entity_not_found",
                    format!("no {name} matches {value}"),
                ));
            }
            ids
        };
        // Edition filters must retain valid empty releases without inventing track rows.
        let releases: BTreeSet<_> = match kind {
            EntityKind::Artist => catalog
                .releases
                .iter()
                .filter(|release| {
                    release
                        .album_artist_id
                        .is_some_and(|id| entities.contains(&id))
                })
                .map(|release| release.id)
                .collect(),
            EntityKind::Label => catalog
                .releases
                .iter()
                .filter(|release| release.label_ids.iter().any(|id| entities.contains(id)))
                .map(|release| release.id)
                .collect(),
            EntityKind::Genre => entities
                .into_iter()
                .flat_map(|id| catalog.releases_of_genre(id))
                .collect(),
            _ => return Err(invalid_query("unsupported album filter kind")),
        };
        match &mut filtered {
            Some(selected) => selected.retain(|id| releases.contains(id)),
            None => filtered = Some(releases),
        }
    }
    if let Some(year) = &query.year {
        let year = u32::try_from(decimal(year, "year", false)?)
            .map_err(|_| invalid_query("year is too large"))?;
        let releases: BTreeSet<_> = catalog
            .releases
            .iter()
            .filter(|release| release.year == Some(year))
            .map(|release| release.id)
            .collect();
        match &mut filtered {
            Some(selected) => selected.retain(|id| releases.contains(id)),
            None => filtered = Some(releases),
        }
    }
    Ok(filtered)
}

async fn albums(
    State(state): State<ApiState>,
    query: Result<Query<BrowseQuery>, QueryRejection>,
) -> Result<Json<Page<ReleaseItem>>, ApiError> {
    let Query(query) = query.map_err(|rejection| invalid_query(rejection.body_text()))?;
    let options = browse_options(&query, EntityKind::Release)?;
    crate::inspection::inspect(state, move |state| album_page(state, &query, &options)).await
}

fn album_page(
    state: &ApiState,
    query: &BrowseQuery,
    options: &BrowseOptions,
) -> Result<Page<ReleaseItem>, ApiError> {
    let guard = state.catalog.blocking_read();
    let catalog = guard.as_ref().ok_or_else(unavailable)?;
    let filtered = album_filter(catalog, query)?;
    let mut rows: Vec<_> = catalog
        .releases
        .iter()
        .filter(|release| {
            filtered
                .as_ref()
                .is_none_or(|ids| ids.contains(&release.id))
                && options
                    .name
                    .as_ref()
                    .is_none_or(|name| text::normalize(&release.title).contains(name))
                && query
                    .mbid
                    .as_ref()
                    .is_none_or(|mbid| release.mbid.as_ref() == Some(mbid))
        })
        .collect();
    match options.sort.as_str() {
        "catalog" if options.descending => rows.reverse(),
        "name" | "title" if options.descending => {
            rows.sort_by_cached_key(|release| std::cmp::Reverse(text::normalize(&release.title)))
        }
        "name" | "title" => rows.sort_by_cached_key(|release| text::normalize(&release.title)),
        "year" => rows.sort_by_cached_key(|release| release_year_key(release, options.descending)),
        _ => {}
    }
    let total = rows.len();
    let items = rows
        .into_iter()
        .skip(options.offset)
        .take(options.limit)
        .map(|release| release_item(catalog, release).ok_or_else(unavailable))
        .collect::<Result<_, ApiError>>()?;
    Ok(Page::new(
        items,
        total,
        options.offset,
        options.limit,
        catalog.scanned_at,
    ))
}

fn browse_item(catalog: &Catalog, kind: EntityKind, id: Id) -> Result<BrowseItem, ApiError> {
    let reference = reference(catalog, kind, id).ok_or_else(unavailable)?;
    Ok(match kind {
        EntityKind::Genre => BrowseItem::Genre {
            reference,
            name: catalog.genre(id).ok_or_else(unavailable)?.name.clone(),
            release_count: catalog.releases_of_genre(id).len(),
            track_count: catalog.tracks_of_genre(id).len(),
        },
        EntityKind::Label => {
            let label = catalog.label(id).ok_or_else(unavailable)?;
            BrowseItem::Label {
                reference,
                name: label.name.clone(),
                mbid: label.mbid.clone(),
                release_count: catalog.releases_of_label(id).len(),
                logo: false,
            }
        }
        EntityKind::Work => {
            let work = catalog.work(id).ok_or_else(unavailable)?;
            BrowseItem::Work {
                reference,
                title: work.title.clone(),
                mbid: work.mbid.clone(),
                recording_count: work.recording_ids.len(),
            }
        }
        EntityKind::ReleaseGroup => {
            let group = catalog.release_group(id).ok_or_else(unavailable)?;
            BrowseItem::ReleaseGroup {
                reference,
                title: group.title.clone(),
                mbid: group.mbid.clone(),
                release_count: group.release_ids.len(),
            }
        }
        _ => return Err(invalid_query("unsupported browse kind")),
    })
}

async fn browse(
    State(state): State<ApiState>,
    query: Result<Query<BrowseQuery>, QueryRejection>,
    kind: EntityKind,
) -> Result<Json<Page<BrowseItem>>, ApiError> {
    let Query(query) = query.map_err(|rejection| invalid_query(rejection.body_text()))?;
    let options = browse_options(&query, kind)?;
    crate::inspection::inspect(state, move |state| {
        browse_page(state, &query, &options, kind)
    })
    .await
}

fn browse_page(
    state: &ApiState,
    query: &BrowseQuery,
    options: &BrowseOptions,
    kind: EntityKind,
) -> Result<Page<BrowseItem>, ApiError> {
    if kind == EntityKind::Label
        && let Some(page) = runtime::sqlite_page(state, |reader| {
            let catalog = reader.labels().map_err(runtime::sqlite_read_failed)?;
            let counts = reader.label_counts().map_err(runtime::sqlite_read_failed)?;
            Ok(
                browse_catalog(state, &catalog, query, options, kind, Some(counts))?
                    .with_revision(reader.revision),
            )
        })?
    {
        return Ok(page);
    }
    let guard = state.catalog.blocking_read();
    let catalog = guard.as_ref().ok_or_else(unavailable)?;
    browse_catalog(state, catalog, query, options, kind, None)
}

fn browse_catalog(
    state: &ApiState,
    catalog: &Catalog,
    query: &BrowseQuery,
    options: &BrowseOptions,
    kind: EntityKind,
    label_counts: Option<BTreeMap<Id, usize>>,
) -> Result<Page<BrowseItem>, ApiError> {
    let mut rows: Vec<Id> = match kind {
        EntityKind::Genre => catalog.genres.iter().map(|row| row.id).collect(),
        EntityKind::Label => catalog.labels.iter().map(|row| row.id).collect(),
        EntityKind::Work => catalog.works.iter().map(|row| row.id).collect(),
        EntityKind::ReleaseGroup => catalog.release_groups.iter().map(|row| row.id).collect(),
        _ => return Err(invalid_query("unsupported browse kind")),
    };
    rows.retain(|&id| {
        options.name.as_ref().is_none_or(|name| {
            entity_name(catalog, kind, id)
                .is_some_and(|value| text::normalize(value).contains(name))
        }) && query
            .mbid
            .as_deref()
            .is_none_or(|mbid| entity_mbid(catalog, kind, id) == Some(mbid))
    });
    if options.sort == "albums" {
        let counts = label_counts.clone().unwrap_or_else(|| {
            let mut counts = BTreeMap::<Id, usize>::new();
            for release in &catalog.releases {
                for id in release.label_ids.iter().copied().collect::<BTreeSet<_>>() {
                    *counts.entry(id).or_default() += 1;
                }
            }
            counts
        });
        rows.sort_by_cached_key(|&id| {
            let count = counts.get(&id).copied().unwrap_or_default();
            (
                if options.descending {
                    usize::MAX - count
                } else {
                    count
                },
                text::normalize(entity_name(catalog, kind, id).unwrap_or_default()),
                id,
            )
        });
    } else if options.sort != "catalog" {
        if options.descending {
            rows.sort_by_cached_key(|&id| {
                std::cmp::Reverse(text::normalize(
                    entity_name(catalog, kind, id).unwrap_or_default(),
                ))
            });
        } else {
            rows.sort_by_cached_key(|&id| {
                text::normalize(entity_name(catalog, kind, id).unwrap_or_default())
            });
        }
    } else if options.descending {
        rows.reverse();
    }
    let total = rows.len();
    let sources = if kind == EntityKind::Label {
        Some(crate::inspection::held_sources(state)?)
    } else {
        None
    };
    let items = rows
        .into_iter()
        .skip(options.offset)
        .take(options.limit)
        .map(|id| {
            let mut item = browse_item(catalog, kind, id)?;
            if let BrowseItem::Label {
                logo,
                release_count,
                ..
            } = &mut item
            {
                if let Some(counts) = &label_counts {
                    *release_count = counts.get(&id).copied().unwrap_or_default();
                }
                *logo = sources.as_ref().is_some_and(|sources| {
                    crate::artwork::has_label_logo(catalog, sources, id, &state.data_dir)
                });
            }
            Ok(item)
        })
        .collect::<Result<_, _>>()?;
    Ok(Page::new(
        items,
        total,
        options.offset,
        options.limit,
        catalog.scanned_at,
    ))
}

#[cfg(test)]
#[path = "catalog_commands_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "catalog_credit_tests.rs"]
mod credit_tests;
