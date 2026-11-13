//! Paged client projections retain identities, provenance and contributions.
use super::*;
use aede_core::coverart::Kind;
use aede_core::sources::{Facts, Sources};
use serde_json::{Value, json};
use std::collections::BTreeSet;
#[path = "analysis_coverage.rs"]
mod analysis_coverage;
#[path = "presentation_edition_comparison.rs"]
mod edition_comparison;
#[path = "presentation_tracks.rs"]
pub(crate) mod track_pages;

pub(super) fn routes() -> Router<ApiState> {
    Router::new()
        .route("/api/v1/presentation/artists", get(artists))
        .route("/api/v1/presentation/albums", get(albums))
        .route("/api/v1/presentation/facets", get(facets))
        .route("/api/v1/presentation/playback", get(playback_selection))
        .route("/api/v1/presentation/tracks", get(track_pages::list))
        .route(
            "/api/v1/presentation/edition-comparison",
            get(edition_comparison::read),
        )
        .route(
            "/api/v1/presentation/analysis",
            get(analysis_coverage::list),
        )
}
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Paging {
    offset: Option<usize>,
    limit: Option<usize>,
}
fn bounds(query: Result<Query<Paging>, QueryRejection>) -> Result<(usize, usize), ApiError> {
    let Query(query) = query.map_err(|failure| invalid_query(failure.body_text()))?;
    let limit = query.limit.unwrap_or(DEFAULT_LIMIT);
    if limit == 0 || limit > MAX_LIMIT {
        return Err(invalid_query("limit must be between 1 and 200"));
    }
    Ok((query.offset.unwrap_or(0), limit))
}
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct CataloguePaging {
    offset: Option<usize>,
    limit: Option<usize>,
    #[serde(rename = "ref")]
    reference: Option<String>,
    refs: Option<String>,
    q: Option<String>,
    sort: Option<String>,
    order: Option<String>,
    artist: Option<String>,
    label: Option<String>,
    year_min: Option<u32>,
    year_max: Option<u32>,
    unknown_year: Option<bool>,
    added_min: Option<i64>,
    added_max: Option<i64>,
    initial_min: Option<u32>,
    initial_max: Option<u32>,
    compilation: Option<bool>,
    boxset: Option<bool>,
    view: Option<String>,
    countries: Option<String>,
    genres: Option<String>,
    composers: Option<String>,
}

impl CataloguePaging {
    fn has_filters(&self) -> bool {
        self.reference.is_some()
            || self.q.is_some()
            || self.sort.is_some()
            || self.order.is_some()
            || self.artist.is_some()
            || self.label.is_some()
            || self.year_min.is_some()
            || self.year_max.is_some()
            || self.unknown_year.is_some()
            || self.added_min.is_some()
            || self.added_max.is_some()
            || self.initial_min.is_some()
            || self.initial_max.is_some()
            || self.compilation.is_some()
            || self.boxset.is_some()
            || self.view.is_some()
            || self.countries.is_some()
            || self.genres.is_some()
            || self.composers.is_some()
    }

    fn references(&self, kind: EntityKind) -> Result<Option<Vec<String>>, ApiError> {
        if self.refs.is_some() && self.has_filters() {
            return Err(invalid_query("invalid catalogue reference selection"));
        }
        parse_references(self.refs.as_deref(), kind)
    }

    fn facet_filters(&self, album: bool) -> Result<FacetFilters, ApiError> {
        let invalid = || invalid_query("invalid catalogue facet selection");
        if !matches!(
            (album, self.view.as_deref()),
            (_, None)
                | (false, Some("artists" | "countries" | "genres"))
                | (true, Some("composers"))
        ) || self.countries.is_some() && self.view.as_deref() != Some("countries")
            || self.genres.is_some() && self.view.as_deref() != Some("genres")
            || self.composers.is_some() && self.view.as_deref() != Some("composers")
        {
            return Err(invalid());
        }
        let countries: Vec<Option<String>> = facet_list(self.countries.as_deref())?;
        let genres: Vec<String> = facet_list(self.genres.as_deref())?;
        if countries.iter().flatten().chain(&genres).any(|name| {
            name.trim().is_empty() || name.len() > 256 || name.chars().any(char::is_control)
        }) {
            return Err(invalid());
        }
        let composers = (self.view.as_deref() == Some("composers"))
            .then(|| {
                let values: Vec<String> = facet_list(self.composers.as_deref())?;
                values
                    .into_iter()
                    .map(|token| {
                        EntityRef::parse_token(&token)
                            .filter(|entity| {
                                entity.kind == EntityKind::Artist
                                    && !entity.key.is_empty()
                                    && token.len() <= MAX_REFERENCE_BYTES
                            })
                            .map(|entity| entity.key)
                            .ok_or_else(invalid)
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .transpose()?;
        Ok(FacetFilters {
            countries,
            genres,
            composers,
        })
    }

    fn selection(&self, album: bool) -> Result<store::sqlite::browse::Selection<'_>, ApiError> {
        let bad = || invalid_query("invalid catalogue selection");
        fn key<'a>(value: Option<&'a str>, kind: &str) -> Result<Option<&'a str>, ApiError> {
            value
                .map(|value| {
                    let (prefix, key) = value
                        .split_once(':')
                        .ok_or_else(|| invalid_query("invalid reference"))?;
                    if prefix != kind || key.is_empty() || value.len() > MAX_REFERENCE_BYTES {
                        return Err(invalid_query("invalid reference"));
                    }
                    Ok(key)
                })
                .transpose()
        }
        let years = match (self.year_min, self.year_max, self.unknown_year) {
            (Some(low), Some(high), unknown) if low <= high => {
                Some((low, high, unknown.unwrap_or(true)))
            }
            (None, None, None) => None,
            _ => return Err(bad()),
        };
        let added = match (self.added_min, self.added_max) {
            (None, None) => None,
            (Some(low), Some(high)) if album && low >= 0 && low <= high => Some((low, high)),
            _ => return Err(bad()),
        };
        let alphabet = match (self.initial_min, self.initial_max) {
            (Some(low), Some(high)) if low <= high && high <= 26 => Some((low, high)),
            (None, None) => None,
            _ => return Err(bad()),
        };
        if self.q.as_ref().is_some_and(|query| query.len() > 512)
            || !album
                && (self.artist.is_some()
                    || self.label.is_some()
                    || self.compilation.is_some()
                    || self.boxset.is_some())
        {
            return Err(bad());
        }
        Ok(store::sqlite::browse::Selection {
            reference: key(
                self.reference.as_deref(),
                if album { "release" } else { "artist" },
            )?,
            query: self.q.as_deref().unwrap_or_default(),
            by_name: match self.sort.as_deref() {
                None | Some("catalog") => false,
                Some("name") => true,
                _ => return Err(bad()),
            },
            descending: match self.order.as_deref() {
                None | Some("asc") => false,
                Some("desc") => true,
                _ => return Err(bad()),
            },
            artist: key(self.artist.as_deref(), "artist")?,
            label: key(self.label.as_deref(), "label")?,
            years,
            added,
            alphabet,
            compilation: self.compilation.unwrap_or(false),
            boxset: self.boxset.unwrap_or(false),
            principal: matches!(
                self.view.as_deref(),
                Some("artists" | "countries" | "genres")
            ),
            ..Default::default()
        })
    }
}

struct FacetFilters {
    countries: Vec<Option<String>>,
    genres: Vec<String>,
    composers: Option<Vec<String>>,
}
fn facet_list<T: serde::de::DeserializeOwned>(input: Option<&str>) -> Result<Vec<T>, ApiError> {
    if let Some(input) = input
        && input.len() <= 8192
        && let Ok(values) = serde_json::from_str::<Vec<T>>(input)
        && values.len() <= 256
    {
        return Ok(values);
    }
    if input.is_none() {
        Ok(Vec::new())
    } else {
        Err(invalid_query("invalid catalogue facet list"))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FacetQuery {
    kind: String,
    offset: Option<usize>,
    limit: Option<usize>,
}
async fn facets(
    State(state): State<ApiState>,
    query: Result<Query<FacetQuery>, QueryRejection>,
) -> Result<Json<Page<Value>>, ApiError> {
    let Query(query) = query.map_err(|failure| invalid_query(failure.body_text()))?;
    let (offset, limit) = bounds(Ok(Query(Paging {
        offset: query.offset,
        limit: query.limit,
    })))?;
    if !matches!(query.kind.as_str(), "countries" | "genres") {
        return Err(invalid_query("invalid catalogue facet kind"));
    }
    inspection::inspect(state, move |state| {
        runtime::sqlite_page(state, |reader| {
            let rows: Vec<_> = if query.kind == "countries" {
                let sources = inspection::held_sources(&state.data_dir)?;
                reader
                    .origin_groups(&sources)
                    .map_err(runtime::sqlite_read_failed)?
                    .into_iter()
                    .map(|(key, ids)| json!({"key": key, "count": ids.len()}))
                    .collect()
            } else {
                reader
                    .artist_genres()
                    .map_err(runtime::sqlite_read_failed)?
                    .into_iter()
                    .map(|name| json!({"key":name}))
                    .collect()
            };
            let total = rows.len();
            Ok(Page::new(
                rows.into_iter().skip(offset).take(limit).collect(),
                total,
                offset,
                limit,
                reader.scanned_at,
            )
            .with_revision(reader.revision))
        })?
        .ok_or_else(|| invalid_query("catalogue facets require SQLite"))
    })
    .await
}

fn parse_references(raw: Option<&str>, kind: EntityKind) -> Result<Option<Vec<String>>, ApiError> {
    let Some(raw) = raw else { return Ok(None) };
    let invalid = || invalid_query("invalid catalogue reference selection");
    if raw.len() > 64 * 1024 {
        return Err(invalid());
    }
    let tokens: Vec<String> = serde_json::from_str(raw).map_err(|_| invalid())?;
    if tokens.is_empty() || tokens.len() > MAX_LIMIT {
        return Err(invalid());
    }
    tokens
        .into_iter()
        .map(|token| {
            EntityRef::parse_token(&token)
                .filter(|entity| {
                    entity.kind == kind
                        && !entity.key.is_empty()
                        && !entity.key.contains('\0')
                        && token.len() <= MAX_REFERENCE_BYTES
                })
                .map(|entity| entity.key)
                .ok_or_else(invalid)
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

fn catalogue_window(
    catalog: &Catalog,
    kind: EntityKind,
    keys: Option<&[String]>,
    available: impl ExactSizeIterator<Item = Id>,
    offset: usize,
    limit: usize,
) -> (Vec<Id>, usize) {
    let Some(keys) = keys else {
        let total = available.len();
        return (available.skip(offset).take(limit).collect(), total);
    };
    let mut seen = BTreeSet::new();
    let matches: Vec<_> = keys
        .iter()
        .filter_map(|key| EntityRef::new(kind, key).resolve(catalog))
        .filter(|&id| seen.insert(id))
        .collect();
    let total = matches.len();
    (
        matches.into_iter().skip(offset).take(limit).collect(),
        total,
    )
}

fn reference_of(catalog: &Catalog, kind: EntityKind, id: Id) -> Result<String, ApiError> {
    reference(catalog, kind, id).ok_or_else(unavailable)
}
fn related_releases(catalog: &Catalog, id: Id) -> Vec<Id> {
    let mut releases: BTreeSet<_> = catalog.releases_of_artist(id).into_iter().collect();
    releases.extend(
        catalog
            .releases
            .iter()
            .filter(|release| release.album_artist_id == Some(id))
            .map(|release| release.id),
    );
    releases.into_iter().collect()
}
fn artist_row(
    catalog: &Catalog,
    sources: &Sources,
    data_dir: &Path,
    artist: &aede_core::model::Artist,
) -> Result<Value, ApiError> {
    let entity = EntityRef::of(catalog, EntityKind::Artist, artist.id).ok_or_else(unavailable)?;
    let origin = crate::catalog_commands::artist_origin(catalog, &entity, sources);
    let activity = crate::catalog_commands::artist_activity(catalog, &entity, sources);
    let display = crate::catalogue_evidence::artist_display(artist, &entity, sources);
    let releases = related_releases(catalog, artist.id);
    let genres: BTreeSet<_> = releases
        .iter()
        .flat_map(|id| catalog.genres_of(EntityKind::Release, *id))
        .map(|genre| genre.name.clone())
        .collect();
    let biography = sources
        .about(&entity)
        .filter(|record| sources.is_trusted(catalog, record))
        .find_map(|record| {
            if let Facts::Artist(facts) = &record.facts {
                facts.summary.as_ref()
            } else {
                None
            }
        });
    let folders = crate::artwork::artist_folders(catalog, sources, artist.id, data_dir);
    let media = |kind| {
        folders
            .iter()
            .any(|folder| crate::artwork::beside(folder.clone(), kind).is_some())
    };
    let relations:Vec<_>=catalog.neighbours_of_artist(artist.id).into_iter().map(|(other,weight,kind)|json!({"reference":reference(catalog,EntityKind::Artist,other.id),"name":other.name,"weight":weight,"kind":kind,"source":"tags"})).collect();
    Ok(
        json!({"reference":entity.to_token(),"name":artist.name,"sort_name":display.sort_name,"genre":genres.iter().cloned().collect::<Vec<_>>().join(" · "),"genres":genres,"country":origin.country_code.as_ref().or(origin.area.as_ref()),"country_code":origin.country_code,"origin":origin,"activity":activity,"biography":biography.map(|prose|prose.text.as_str()).unwrap_or(""),"biography_credit":biography.map(|prose|json!({"url":prose.url,"lang":prose.lang,"licence":prose.licence})),"artwork":false,"media":{"banner":media(Kind::Banner),"background":media(Kind::Background),"portrait":media(Kind::Artist),"logo":media(Kind::Logo)},"release_refs":releases.into_iter().map(|id|reference_of(catalog,EntityKind::Release,id)).collect::<Result<Vec<_>,_>>()?,"search_fields":[display.sort_name,artist.mbid.as_deref().unwrap_or(""),display.aliases.join(" ")],"relations":relations}),
    )
}
fn source_format(
    properties: &aede_core::tags::AudioProperties,
) -> (&str, &str, Option<u32>, Option<u16>) {
    (
        &properties.container,
        &properties.codec,
        properties.sample_rate,
        properties.bit_depth,
    )
}

fn album_row(
    catalog: &Catalog,
    release: &aede_core::model::Release,
    composers: &std::collections::BTreeMap<Id, BTreeSet<Id>>,
) -> Result<Value, ApiError> {
    let reference = reference_of(catalog, EntityKind::Release, release.id)?;
    let mut contributors: BTreeSet<_> = catalog
        .credits_on(EntityKind::Release, release.id)
        .into_iter()
        .map(|(artist, _)| artist.id)
        .collect();
    let mut formats = BTreeSet::new();
    let mut search: Vec<_> = composers
        .get(&release.id)
        .into_iter()
        .flatten()
        .filter_map(|id| catalog.artist(*id))
        .flat_map(|artist| {
            std::iter::once(artist.name.clone()).chain(artist.aliases.iter().cloned())
        })
        .collect();
    if let Some(artist) = release.album_artist_id.and_then(|id| catalog.artist(id)) {
        search.push(artist.name.clone());
        search.push(artist.sort_name.clone());
        search.extend(artist.aliases.iter().cloned());
    }
    for id in &release.track_ids {
        if let Some(track) = catalog.track(*id) {
            contributors.extend(
                catalog
                    .credits_on(EntityKind::Track, *id)
                    .into_iter()
                    .map(|(artist, _)| artist.id),
            );
            if let Some(file) = catalog.file(track.file_id) {
                formats.insert(source_format(&file.properties));
                for (name, values) in &file.tags {
                    search.push(name.clone());
                    search.extend(values.iter().cloned());
                }
            }
        }
    }
    if let Some(artist) = release.album_artist_id {
        contributors.insert(artist);
    }
    let genres: Vec<_> = catalog
        .genres_of(EntityKind::Release, release.id)
        .iter()
        .map(|genre| genre.name.clone())
        .collect();
    let audio_formats: Vec<_> = formats.into_iter().map(|(container, codec, rate, depth)| {
        json!({"container":container,"codec":codec,"sample_rate":rate,"bit_depth":depth})
    }).collect();
    // Send each distinct search field once in order of first appearance.
    let mut seen = std::collections::HashSet::new();
    search.retain(|field| seen.insert(field.clone()));
    let mut row = json!({"reference":reference,"artist":release.album_artist_id.and_then(|id|crate::catalog::reference(catalog,EntityKind::Artist,id)),"title":release.title,"year":release.year,"compilation":release.is_compilation,"tags":genres,"composers":composers.get(&release.id).into_iter().flatten().map(|id|reference_of(catalog,EntityKind::Artist,*id).map(|reference|json!({"reference":reference,"name":catalog.artist(*id).map(|artist| artist.name.as_str())}))).collect::<Result<Vec<_>,_>>()?,"contributors":contributors.into_iter().map(|id|reference_of(catalog,EntityKind::Artist,id)).collect::<Result<Vec<_>,_>>()?,"cover":crate::subsonic::artwork::candidate(release).is_some_and(|source|crate::subsonic::artwork::available(&source)),"track_count":release.track_ids.len(),"added_at":catalog.release_added_at(release.id),"search_fields":search});
    row["audio_formats"] = audio_formats.into();
    row["disc_count"] = catalog.release_disc_count(release.id).into();
    Ok(row)
}
async fn artists(
    State(state): State<ApiState>,
    query: Result<Query<CataloguePaging>, QueryRejection>,
) -> Result<Json<Page<Value>>, ApiError> {
    let Query(query) = query.map_err(|failure| invalid_query(failure.body_text()))?;
    let (offset, limit) = bounds(Ok(Query(Paging {
        offset: query.offset,
        limit: query.limit,
    })))?;
    inspection::inspect(state, move |state| {
        let references = query.references(EntityKind::Artist)?;
        let mut selection = query.selection(false)?;
        selection.references = references.as_deref();
        let facets = query.facet_filters(false)?;
        selection.genres = &facets.genres;
        let sources = inspection::held_sources(&state.data_dir)?;
        if let Some(page) = runtime::sqlite_page(state, |reader| {
            let eligible = if facets.countries.is_empty() {
                None
            } else {
                Some(
                    reader
                        .origin_groups(&sources)
                        .map_err(runtime::sqlite_read_failed)?
                        .into_iter()
                        .filter(|(country, _)| facets.countries.contains(country))
                        .flat_map(|(_, ids)| ids)
                        .collect::<Vec<_>>(),
                )
            };
            let selection = store::sqlite::browse::Selection {
                origin_artists: eligible.as_deref(),
                ..selection
            };
            let window = reader
                .select_artists(offset, limit, &selection)
                .map_err(runtime::sqlite_read_failed)?;
            let items = window
                .ids
                .iter()
                .map(|&id| {
                    let artist = window.catalog.artist(id).ok_or_else(unavailable)?;
                    let mut row = artist_row(&window.catalog, &sources, &state.data_dir, artist)?;
                    if selection.principal && row["media"]["portrait"] != true {
                        let cover = related_releases(&window.catalog, id)
                            .into_iter()
                            .filter_map(|id| window.catalog.release(id))
                            .find(|release| {
                                crate::subsonic::artwork::candidate(release).is_some_and(|source| {
                                    crate::subsonic::artwork::available(&source)
                                })
                            });
                        if let Some(release) = cover {
                            row["cover_release"] =
                                reference_of(&window.catalog, EntityKind::Release, release.id)?
                                    .into();
                        }
                    }
                    Ok::<_, ApiError>(row)
                })
                .collect::<Result<_, _>>()?;
            let mut page = Page::new(items, window.total, offset, limit, reader.scanned_at)
                .with_revision(reader.revision);
            if offset == 0
                && query.view.is_none()
                && query.reference.is_none()
                && references.is_none()
                && query.sort.is_none()
                && query.q.is_none()
            {
                let count = |kind| reader.count(kind).map_err(runtime::sqlite_read_failed);
                page.catalogue_on_demand = Some(json!({
                    "artists": count("artist")?, "albums": count("release")?,
                    "labels": count("label")?, "tracks": count("track")?,
                    "revision": reader.revision.to_string(),
                    "years": reader.years().map_err(runtime::sqlite_read_failed)?,
                }));
            }
            Ok(page)
        })? {
            return Ok(page);
        }
        if query.has_filters() {
            return Err(invalid_query("catalogue selection requires SQLite"));
        }
        let guard = state.catalog.blocking_read();
        let catalog = guard.as_ref().ok_or_else(unavailable)?;
        let (ids, total) = catalogue_window(
            catalog,
            EntityKind::Artist,
            references.as_deref(),
            catalog.artists.iter().map(|row| row.id),
            offset,
            limit,
        );
        let items = ids
            .into_iter()
            .map(|id| {
                artist_row(
                    catalog,
                    &sources,
                    &state.data_dir,
                    catalog.artist(id).ok_or_else(unavailable)?,
                )
            })
            .collect::<Result<_, _>>()?;
        Ok(Page::new(items, total, offset, limit, catalog.scanned_at))
    })
    .await
}

fn album_rows(catalog: &Catalog, sources: &Sources, ids: &[Id]) -> Result<Vec<Value>, ApiError> {
    let composers = catalog.composers_by_release();
    let categories = aede_core::release_types::categories_for_releases(catalog, sources, ids);
    ids.iter()
        .map(|id| {
            let release = catalog.release(*id).ok_or_else(unavailable)?;
            let mut row = album_row(catalog, release, &composers)?;
            row["release_category"] = categories
                .get(id)
                .copied()
                .unwrap_or(aede_core::release_types::ReleaseCategory::Unknown)
                .as_str()
                .into();
            Ok(row)
        })
        .collect()
}

async fn albums(
    State(state): State<ApiState>,
    query: Result<Query<CataloguePaging>, QueryRejection>,
) -> Result<Json<Page<Value>>, ApiError> {
    let Query(query) = query.map_err(|failure| invalid_query(failure.body_text()))?;
    let (offset, limit) = bounds(Ok(Query(Paging {
        offset: query.offset,
        limit: query.limit,
    })))?;
    inspection::inspect(state, move |state| {
        let references = query.references(EntityKind::Release)?;
        let facets = query.facet_filters(true)?;
        let selection = store::sqlite::browse::Selection {
            references: references.as_deref(),
            composers: facets.composers.as_deref(),
            ..query.selection(true)?
        };
        let sources = inspection::held_sources(&state.data_dir)?;
        if let Some(page) = runtime::sqlite_page(state, |reader| {
            let window = reader
                .select_albums(offset, limit, &selection)
                .map_err(runtime::sqlite_read_failed)?;
            let items = album_rows(&window.catalog, &sources, &window.ids)?;
            Ok(
                Page::new(items, window.total, offset, limit, reader.scanned_at)
                    .with_revision(reader.revision),
            )
        })? {
            return Ok(page);
        }
        if query.has_filters() {
            return Err(invalid_query("catalogue selection requires SQLite"));
        }
        let guard = state.catalog.blocking_read();
        let catalog = guard.as_ref().ok_or_else(unavailable)?;
        let (ids, total) = catalogue_window(
            catalog,
            EntityKind::Release,
            references.as_deref(),
            catalog.releases.iter().map(|row| row.id),
            offset,
            limit,
        );
        let items = album_rows(catalog, &sources, &ids)?;
        Ok(Page::new(items, total, offset, limit, catalog.scanned_at))
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlaybackQuery {
    #[serde(rename = "ref")]
    reference: String,
}
pub(super) fn playback_rows(catalog: &Catalog, token: &str) -> Result<Vec<Value>, ApiError> {
    if token.len() > MAX_REFERENCE_BYTES {
        return Err(invalid_query("reference is too long"));
    }
    let entity = EntityRef::parse_token(token)
        .ok_or_else(|| invalid_query("invalid selection reference"))?;
    let id = entity.resolve(catalog).ok_or_else(|| {
        error(
            StatusCode::NOT_FOUND,
            "entity_not_found",
            "selection is no longer available",
        )
    })?;
    if entity.kind == EntityKind::Track {
        return Ok(vec![playback_track_row(catalog, id)?]);
    }
    let ids = match entity.kind {
        EntityKind::Release => vec![id],
        EntityKind::Artist => catalog.playback_release_order(catalog.releases_as_album_artist(id)),
        EntityKind::Label => catalog.playback_release_order(catalog.releases_of_label(id)),
        _ => {
            return Err(invalid_query(
                "selection must be an artist, album, track or label",
            ));
        }
    };
    let mut rows = Vec::new();
    for id in ids {
        let release = catalog.release(id).ok_or_else(unavailable)?;
        let reference = reference_of(catalog, EntityKind::Release, id)?;
        for (index, id) in release.track_ids.iter().enumerate() {
            if rows.len() >= 4096 {
                return Err(invalid_query("selection exceeds 4096 tracks"));
            }
            let track = catalog.track(*id).ok_or_else(unavailable)?;
            rows.push(json!({"reference": reference_of(catalog, EntityKind::Track, *id)?, "title": track.title, "release": reference, "number": index + 1, "album_total": release.track_ids.len(), "album": playback_album(catalog, release, &reference)}));
        }
    }
    Ok(rows)
}

pub(super) fn playback_album(
    catalog: &Catalog,
    release: &aede_core::model::Release,
    reference: &str,
) -> Value {
    let artist = release.album_artist_id.and_then(|id| catalog.artist(id));
    json!({
        "reference": reference, "title": release.title, "year": release.year,
        "artist": artist.and_then(|a| crate::catalog::reference(catalog, EntityKind::Artist, a.id)),
        "artist_name": artist.map(|a| &a.name), "compilation": release.is_compilation,
        "track_count": release.track_ids.len(), "tags": [],
    })
}
/// Render an already resolved catalogue track without repeating reference resolution.
pub(super) fn playback_track_row(catalog: &Catalog, id: Id) -> Result<Value, ApiError> {
    let track = catalog.track(id).ok_or_else(unavailable)?;
    let release = track.release_id.and_then(|id| catalog.release(id));
    let position = release.and_then(|r| r.track_ids.iter().position(|p| *p == id));
    let reference = release
        .map(|r| reference_of(catalog, EntityKind::Release, r.id))
        .transpose()?;
    Ok(
        json!({"reference":reference_of(catalog,EntityKind::Track,id)?,"title":track.title,
        "release":reference,"album":release.zip(reference.as_deref()).map(|(release, reference)| playback_album(catalog, release, reference)),
        "number":position.map_or(1, |p| p+1), "album_total":release.map_or(1, |r| r.track_ids.len())}),
    )
}
async fn playback_selection(
    State(state): State<ApiState>,
    query: Result<Query<PlaybackQuery>, QueryRejection>,
) -> Result<Json<Value>, ApiError> {
    let Query(query) = query.map_err(|failure| invalid_query(failure.body_text()))?;
    let permit = inspection::playback_read_slot(&state)
        .await
        .map_err(|_| inspection::busy())?;
    inspection::inspect_admitted(state, permit, move |state| {
        let guard = state.catalog.blocking_read();
        let catalog = guard.as_ref().ok_or_else(unavailable)?;
        Ok(json!({"items": playback_rows(catalog, &query.reference)?, "scanned_at": catalog.scanned_at}))
    }).await
}

#[cfg(test)]
#[path = "presentation_tests.rs"]
mod tests;
