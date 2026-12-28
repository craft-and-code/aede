//! Structured, read-only diagnostics and searches over the core catalog.

use super::*;
use aede_core::{doctor, query, sources, stats};
use std::{
    collections::{BTreeMap, BTreeSet},
    hash::{DefaultHasher, Hash, Hasher},
};

const MAX_TEXT_BYTES: usize = MAX_SEARCH_TEXT_BYTES;
const MAX_QUERY_PARTS: usize = 64;
const ISSUE_FILE_PREVIEW: usize = 20;

pub(super) fn routes() -> Router<ApiState> {
    Router::new()
        .route("/api/v1/doctor", get(diagnose))
        .route("/api/v1/stats", get(statistics))
        .route("/api/v1/roots", get(roots))
        .route("/api/v1/roles", get(roles))
        .route("/api/v1/search", get(search))
        .route("/api/v1/query", get(run_query))
        .route("/api/v1/countries", get(countries))
        .route("/api/v1/years", get(years))
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Parameters {
    offset: Option<String>,
    limit: Option<String>,
    q: Option<String>,
    comments: Option<String>,
    severity: Option<String>,
    sort: Option<String>,
}

#[derive(Clone, Copy)]
struct Window {
    offset: usize,
    limit: usize,
}

impl Window {
    fn page<T>(self, rows: Vec<T>, scanned_at: u64) -> Page<T> {
        let total = rows.len();
        Page::new(
            rows.into_iter()
                .skip(self.offset)
                .take(self.limit)
                .collect(),
            total,
            self.offset,
            self.limit,
            scanned_at,
        )
    }
}

async fn parameters(
    input: Result<Query<Parameters>, QueryRejection>,
    allowed: &[&str],
    request: Request,
) -> Result<(Parameters, Window), ApiError> {
    let Query(params) = input.map_err(|rejection| invalid_query(rejection.body_text()))?;
    personal::empty_body(&personal::body(request).await?)?;
    for (name, present) in [
        ("q", params.q.is_some()),
        ("comments", params.comments.is_some()),
        ("severity", params.severity.is_some()),
        ("sort", params.sort.is_some()),
    ] {
        if present && !allowed.contains(&name) {
            return Err(invalid_query(format!(
                "{name} is not supported for this route"
            )));
        }
    }
    let (offset, limit) = page_bounds(params.offset.as_deref(), params.limit.as_deref())?;
    Ok((params, Window { offset, limit }))
}

fn required_text(params: &Parameters) -> Result<&str, ApiError> {
    let value = params
        .q
        .as_deref()
        .ok_or_else(|| invalid_query("q is required"))?;
    if value.len() > MAX_TEXT_BYTES || value.trim().is_empty() {
        return Err(invalid_query(format!(
            "q must contain text and be at most {MAX_TEXT_BYTES} bytes"
        )));
    }
    Ok(value)
}

pub(super) fn held_sources(state: &ApiState) -> Result<sources::Sources, ApiError> {
    let held = sources::load(&sources::sources_path(&state.data_dir))
        .map(|held| held.unwrap_or_default())
        .map_err(|failure| {
            eprintln!("API source inspection failed: {failure}");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "sources_unavailable",
                "stored source claims could not be read",
            )
        })?;
    parental::visible_sources(state, held)
}

pub(super) enum PlaybackReadFailure {
    Busy,
    Shutdown,
}

/// Waveform decoding and navigation may occupy inspections for seconds. Keep
/// explicit playback reads bounded independently so they cannot starve startup.
/// The actual worker retains admission even after client cancellation.
pub(super) async fn playback_read_slot(
    state: &ApiState,
) -> Result<tokio::sync::OwnedSemaphorePermit, PlaybackReadFailure> {
    playback_slot(state, state.playback_preparation_slots.clone()).await
}

/// Share bounded FIFO admission between playback preparation and socket replacement.
pub(super) async fn playback_slot(
    state: &ApiState,
    slots: Arc<tokio::sync::Semaphore>,
) -> Result<tokio::sync::OwnedSemaphorePermit, PlaybackReadFailure> {
    let mut shutdown = state.shutdown.subscribe();
    tokio::select! {
        biased;
        _ = shutdown.recv() => Err(PlaybackReadFailure::Shutdown),
        permit = tokio::time::timeout(
            Duration::from_secs(2),
            slots.acquire_owned(),
        ) => permit.map_err(|_| PlaybackReadFailure::Busy)?
            .map_err(|_| PlaybackReadFailure::Busy),
    }
}

/// CPU-bound graph inspection and local store reads never occupy a runtime
/// worker. Keep the permit until the blocking work finishes, even if its HTTP
/// client disconnects; dropping a handler must not bypass the admission limit.
pub(super) async fn inspect<T, F>(state: ApiState, operation: F) -> Result<Json<T>, ApiError>
where
    T: Send + 'static,
    F: FnOnce(&ApiState) -> Result<T, ApiError> + Send + 'static,
{
    let permit = state
        .inspection_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| busy())?;
    inspect_admitted(state, permit, operation).await
}

pub(super) fn busy() -> ApiError {
    error(
        StatusCode::TOO_MANY_REQUESTS,
        "inspection_busy",
        "too many catalog inspections; retry later",
    )
}

/// Run with the inspection permit acquired by the caller's admitted read.
pub(super) async fn inspect_admitted<T, F>(
    state: ApiState,
    permit: tokio::sync::OwnedSemaphorePermit,
    operation: F,
) -> Result<Json<T>, ApiError>
where
    T: Send + 'static,
    F: FnOnce(&ApiState) -> Result<T, ApiError> + Send + 'static,
{
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        operation(&state)
    })
    .await
    .map_err(|failure| {
        eprintln!("API catalog inspection failed: {failure}");
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "inspection_failed",
            "catalog inspection could not finish",
        )
    })?
    .map(Json)
}

#[derive(Serialize)]
struct IssueItem {
    #[serde(rename = "type")]
    kind: &'static str,
    label: &'static str,
    severity: &'static str,
    detail: String,
    files: Vec<String>,
    file_count: usize,
    files_truncated: bool,
    subjects: Vec<IssueSubject>,
    facts: BTreeMap<&'static str, String>,
}

/// A catalogue entry a finding is about, with what a client needs to link to it.
#[derive(Serialize)]
struct IssueSubject {
    kind: &'static str,
    reference: String,
    name: String,
}

fn issue_subject(catalog: &Catalog, kind: EntityKind, id: Id) -> Option<IssueSubject> {
    let name = match kind {
        EntityKind::Track => &catalog.track(id)?.title,
        EntityKind::Release => &catalog.release(id)?.title,
        EntityKind::Artist => &catalog.artist(id)?.name,
        _ => return None,
    };
    Some(IssueSubject {
        kind: kind.as_str(),
        reference: reference(catalog, kind, id)?,
        name: name.clone(),
    })
}

fn issue_code(kind: doctor::IssueKind) -> &'static str {
    use doctor::IssueKind::*;
    match kind {
        MissingTitle => "missing_title",
        MissingArtist => "missing_artist",
        MissingAlbum => "missing_album",
        MissingDate => "missing_date",
        MissingTrackNumber => "missing_track_number",
        MissingDuration => "missing_duration",
        DuplicateTrack => "duplicate_track",
        SameAudio => "same_audio",
        DuplicateAlbum => "duplicate_album",
        OtherEdition => "other_edition",
        Md5Mismatch => "md5_mismatch",
        IncompleteAlbum => "incomplete_album",
        MixedQuality => "mixed_quality",
        MissingCover => "missing_cover",
        SuspiciousYear => "suspicious_year",
        DamagedAudio => "damaged_audio",
        SameArtistMaybe => "same_artist_maybe",
        SourceDisagrees => "source_disagrees",
        SourcesDisagree => "sources_disagree",
        SourceNeedsReview => "source_needs_review",
        SourceIdentityConflict => "source_identity_conflict",
        IncompleteSourceCredits => "incomplete_source_credits",
        OrphanedRelationAnnotation => "orphaned_relation_annotation",
    }
}

#[derive(Serialize)]
struct Diagnosis {
    #[serde(flatten)]
    page: Page<IssueItem>,
    summary: BTreeMap<&'static str, usize>,
    unverified_files: usize,
    pending_analyses: usize,
}

fn diagnosis(
    catalog: &Catalog,
    held: &sources::Sources,
    severity: Option<&str>,
    window: Window,
) -> Diagnosis {
    let mut issues = doctor::diagnose(catalog, held);
    if let Some(severity) = severity {
        issues.retain(|issue| issue.severity().label() == severity);
    }
    let mut summary = BTreeMap::from([("error", 0), ("warning", 0), ("info", 0)]);
    for (severity, count) in doctor::summary(&issues) {
        summary.insert(severity.label(), count);
    }
    let scanned_at = catalog.scanned_at;
    let total = issues.len();
    // Naming a subject resolves its reference, so only the requested page pays for it.
    let items = issues
        .into_iter()
        .skip(window.offset)
        .take(window.limit)
        .map(|issue| {
            let subjects = issue
                .subjects
                .iter()
                .take(ISSUE_FILE_PREVIEW)
                .filter_map(|&(kind, id)| issue_subject(catalog, kind, id))
                .collect();
            let file_count = issue.files.len();
            IssueItem {
                kind: issue_code(issue.kind),
                label: issue.kind.label(),
                severity: issue.severity().label(),
                detail: issue.detail,
                files: issue.files.into_iter().take(ISSUE_FILE_PREVIEW).collect(),
                file_count,
                files_truncated: file_count > ISSUE_FILE_PREVIEW,
                subjects,
                facts: issue.facts,
            }
        })
        .collect();
    Diagnosis {
        page: Page::new(items, total, window.offset, window.limit, scanned_at),
        summary,
        unverified_files: catalog
            .files
            .iter()
            .filter(|file| file.integrity.is_none())
            .count(),
        pending_analyses: catalog.pending_analyses(),
    }
}

async fn diagnose(
    State(state): State<ApiState>,
    input: Result<Query<Parameters>, QueryRejection>,
    request: Request,
) -> Result<Json<Diagnosis>, ApiError> {
    let (params, window) = parameters(input, &["severity"], request).await?;
    if params
        .severity
        .as_deref()
        .is_some_and(|value| !["error", "warning", "info"].contains(&value))
    {
        return Err(invalid_query("severity must be error, warning or info"));
    }
    inspect(state, move |state| {
        // A check/import can update conclusions without replacing the catalog.
        // Read all diagnostic inputs under a shared lock instead of reporting
        // stale integrity findings from the cached catalog snapshot.
        let _guard = StoreLock::try_read(&state.data_dir).map_err(|failure| {
            if failure.kind() == std::io::ErrorKind::WouldBlock {
                error(
                    StatusCode::CONFLICT,
                    "store_busy",
                    "Aède data is busy; retry after the current write",
                )
            } else {
                error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "store_error",
                    "Aède data could not be locked for diagnosis",
                )
            }
        })?;
        let catalog = store::load(&store::catalog_path(&state.data_dir))
            .map_err(|_| {
                error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "catalog_read_failed",
                    "catalog or conclusions could not be read",
                )
            })?
            .ok_or_else(unavailable)?;
        let catalog = crate::parental::view_owned(state, catalog)?;
        let held = held_sources(state)?;
        Ok(diagnosis(
            &catalog,
            &held,
            params.severity.as_deref(),
            window,
        ))
    })
    .await
}

#[derive(Serialize)]
struct Bucket {
    label: String,
    count: usize,
    bytes: u64,
}

fn buckets(rows: &[stats::Bucket], window: Window, scanned_at: u64) -> Page<Bucket> {
    Page::new(
        rows.iter()
            .skip(window.offset)
            .take(window.limit)
            .map(|row| Bucket {
                label: row.label.clone(),
                count: row.count,
                bytes: row.bytes,
            })
            .collect(),
        rows.len(),
        window.offset,
        window.limit,
        scanned_at,
    )
}

#[derive(Clone, Serialize)]
struct RoleItem {
    role: String,
    artists: usize,
    credits: usize,
}

fn role_items(catalog: &Catalog) -> Vec<RoleItem> {
    let mut roles = BTreeMap::<&str, (BTreeSet<Id>, usize)>::new();
    for credit in &catalog.credits {
        let (artists, count) = roles.entry(&credit.role).or_default();
        artists.insert(credit.artist_id);
        *count += 1;
    }
    roles
        .into_iter()
        .map(|(role, (artists, credits))| RoleItem {
            role: role.to_string(),
            artists: artists.len(),
            credits,
        })
        .collect()
}

#[derive(Serialize)]
struct ArtistCount {
    reference: Option<String>,
    name: String,
    tracks: usize,
}

fn artist_counts(catalog: &Catalog, counts: &[(Id, usize)], window: Window) -> Page<ArtistCount> {
    let rows = counts
        .iter()
        .skip(window.offset)
        .take(window.limit)
        .filter_map(|&(id, tracks)| {
            let artist = catalog.artist(id)?;
            Some(ArtistCount {
                reference: reference(catalog, EntityKind::Artist, id),
                name: artist.name.clone(),
                tracks,
            })
        })
        .collect();
    Page::new(
        rows,
        counts.len(),
        window.offset,
        window.limit,
        catalog.scanned_at,
    )
}

fn report_page<T: Clone>(rows: &[T], window: Window, scanned_at: u64) -> Page<T> {
    Page::new(
        rows.iter()
            .skip(window.offset)
            .take(window.limit)
            .cloned()
            .collect(),
        rows.len(),
        window.offset,
        window.limit,
        scanned_at,
    )
}

#[derive(Serialize)]
struct Completeness {
    covers: f64,
    years: f64,
    genres: f64,
    mbid: f64,
}

#[derive(Serialize)]
struct Top {
    artists: Page<ArtistCount>,
    writers: Page<ArtistCount>,
}

#[derive(Serialize)]
struct Statistics {
    scanned_at: u64,
    catalog_revision: String,
    files: usize,
    tracks: usize,
    albums: usize,
    compilations: usize,
    artists: usize,
    album_artists: usize,
    labels: usize,
    genres: usize,
    duration_ms: u64,
    bytes: u64,
    tracks_without_album: usize,
    completeness: Completeness,
    by_codec: Page<Bucket>,
    by_quality: Page<Bucket>,
    by_sample_rate: Page<Bucket>,
    by_decade: Page<Bucket>,
    by_country: Page<Bucket>,
    roles: Page<RoleItem>,
    top: Top,
}

struct StatisticsReport {
    catalogue: stats::Stats,
    scanned_at: u64,
    revision: String,
    countries: Vec<stats::Bucket>,
    roles: Vec<RoleItem>,
    artists: Vec<(Id, usize)>,
    writers: Vec<(Id, usize)>,
}

impl StatisticsReport {
    fn build(
        catalog: &Catalog,
        held: &sources::Sources,
        publication: u64,
        scope: Option<&crate::parental::Scope>,
    ) -> Self {
        let countries = stats::country_buckets(catalog, held);
        // Country buckets also depend on source claims, which can change without a catalogue publication.
        let mut revision = DefaultHasher::new();
        publication.hash(&mut revision);
        if let Some(scope) = scope.filter(|scope| scope.policy.filters_catalogue()) {
            scope.owner.hash(&mut revision);
            scope.policy.blocked_artists.hash(&mut revision);
            scope.policy.blocked_albums.hash(&mut revision);
            scope.policy.blocked_tracks.hash(&mut revision);
        }
        for country in &countries {
            (&country.label, country.count).hash(&mut revision);
        }
        Self {
            catalogue: stats::compute(catalog),
            scanned_at: catalog.scanned_at,
            revision: revision.finish().to_string(),
            countries,
            roles: role_items(catalog),
            artists: stats::top_artists(catalog, usize::MAX),
            writers: stats::top_writers(catalog, usize::MAX),
        }
    }
    fn page(&self, catalog: &Catalog, window: Window) -> Statistics {
        let computed = &self.catalogue;
        let scanned_at = self.scanned_at;
        Statistics {
            scanned_at,
            catalog_revision: self.revision.clone(),
            files: computed.files,
            tracks: computed.tracks,
            albums: computed.releases,
            compilations: computed.compilations,
            artists: computed.artists,
            album_artists: computed.album_artists,
            labels: computed.labels,
            genres: computed.genres,
            duration_ms: computed.total_duration_ms,
            bytes: computed.total_bytes,
            tracks_without_album: computed.orphan_tracks,
            completeness: Completeness {
                covers: computed.cover_ratio,
                years: computed.year_ratio,
                genres: computed.genre_ratio,
                mbid: computed.mbid_ratio,
            },
            by_codec: buckets(&computed.by_codec, window, scanned_at),
            by_quality: buckets(&computed.by_quality, window, scanned_at),
            by_sample_rate: buckets(&computed.by_sample_rate, window, scanned_at),
            by_decade: buckets(&computed.by_decade, window, scanned_at),
            by_country: buckets(&self.countries, window, scanned_at),
            roles: report_page(&self.roles, window, scanned_at),
            top: Top {
                artists: artist_counts(catalog, &self.artists, window),
                writers: artist_counts(catalog, &self.writers, window),
            },
        }
    }
}

#[derive(PartialEq, Eq)]
struct StatisticsKey {
    publication: u64,
    // A separately published country claim may change without a catalogue scan.
    source_file: Option<(std::time::SystemTime, u64)>,
    source_change: Option<u64>,
}

#[derive(Default)]
pub(super) struct StatisticsCache {
    report: std::sync::Mutex<Option<(StatisticsKey, Arc<StatisticsReport>)>>,
}

fn statistics_key(data_dir: &Path, publication: u64) -> std::io::Result<StatisticsKey> {
    let path = sources::sources_path(data_dir);
    let source_file = match std::fs::metadata(&path) {
        Ok(metadata) => Some((metadata.modified()?, metadata.len())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    Ok(StatisticsKey {
        publication,
        source_file,
        source_change: runtime::change_stamp(&path),
    })
}

async fn statistics(
    State(state): State<ApiState>,
    input: Result<Query<Parameters>, QueryRejection>,
    request: Request,
) -> Result<Json<Statistics>, ApiError> {
    let (_, window) = parameters(input, &[], request).await?;
    inspect(state, move |state| {
        let guard = state.catalog.blocking_read();
        let catalog = guard.as_ref().ok_or_else(unavailable)?;
        let publication = state.parental.catalog_revision();
        let build = || {
            held_sources(state).map(|sources| {
                StatisticsReport::build(
                    catalog,
                    &sources,
                    publication,
                    state.parental_scope.as_ref(),
                )
            })
        };
        // The shared slot holds only the unrestricted projection. Supervised catalogues
        // must neither read it nor fill it with another account's visibility.
        if state.parental_scope.is_some() {
            return build().map(|report| report.page(catalog, window));
        }
        let Ok(key) = statistics_key(&state.data_dir, publication) else {
            return build().map(|report| report.page(catalog, window));
        };
        let mut cache = state.statistics.report.lock().map_err(|_| unavailable())?;
        if let Some((cached_key, report)) = &*cache
            && *cached_key == key
        {
            return Ok(report.page(catalog, window));
        }
        let report = Arc::new(build()?);
        let page = report.page(catalog, window);
        // An external claim writer can replace its file during calculation.
        if statistics_key(&state.data_dir, publication).is_ok_and(|current| current == key) {
            *cache = Some((key, report));
        }
        Ok(page)
    })
    .await
}

async fn roles(
    State(state): State<ApiState>,
    input: Result<Query<Parameters>, QueryRejection>,
    request: Request,
) -> Result<Json<Page<RoleItem>>, ApiError> {
    let (_, window) = parameters(input, &[], request).await?;
    inspect(state, move |state| {
        let guard = state.catalog.blocking_read();
        let catalog = guard.as_ref().ok_or_else(unavailable)?;
        Ok(window.page(role_items(catalog), catalog.scanned_at))
    })
    .await
}

#[derive(Serialize)]
struct RootItem {
    status: &'static str,
    path: Option<String>,
    tracks: usize,
    duration_ms: u64,
    bytes: u64,
}

fn root_item(status: &'static str, path: Option<String>, totals: stats::SourceTotals) -> RootItem {
    RootItem {
        status,
        path,
        tracks: totals.tracks,
        duration_ms: totals.duration_ms,
        bytes: totals.bytes,
    }
}

fn track_totals(catalog: &Catalog, tracks: impl IntoIterator<Item = Id>) -> stats::SourceTotals {
    let mut totals = stats::SourceTotals::default();
    let mut files = std::collections::BTreeSet::new();
    for track in tracks.into_iter().filter_map(|id| catalog.track(id)) {
        totals.tracks += 1;
        totals.duration_ms = totals
            .duration_ms
            .saturating_add(track.duration_ms.unwrap_or(0));
        if let Some(file) = catalog
            .file(track.file_id)
            .filter(|file| files.insert(file.id))
        {
            totals.files += 1;
            totals.bytes = totals.bytes.saturating_add(file.source_bytes());
        }
    }
    totals
}

fn root_items(catalog: &Catalog) -> Vec<RootItem> {
    let mut items = Vec::new();
    for root in &catalog.roots {
        items.push(root_item(
            "watched",
            Some(root.clone()),
            stats::root_totals(catalog, Some(root)),
        ));
    }
    for root in &catalog.excluded {
        items.push(root_item(
            "excluded",
            Some(root.clone()),
            stats::root_totals(catalog, Some(root)),
        ));
    }
    let orphaned = stats::root_totals(catalog, None);
    if orphaned.files > 0 {
        items.push(root_item("unwatched", None, orphaned));
    }
    items
}

#[derive(Serialize)]
struct RootTotals {
    tracks: usize,
    duration_ms: u64,
    bytes: u64,
}

#[derive(Serialize)]
struct Roots {
    #[serde(flatten)]
    page: Page<RootItem>,
    totals: RootTotals,
}

async fn roots(
    State(state): State<ApiState>,
    input: Result<Query<Parameters>, QueryRejection>,
    request: Request,
) -> Result<Json<Roots>, ApiError> {
    let (_, window) = parameters(input, &[], request).await?;
    inspect(state, move |state| {
        let guard = state.catalog.blocking_read();
        let catalog = guard.as_ref().ok_or_else(unavailable)?;
        Ok(Roots {
            page: window.page(root_items(catalog), catalog.scanned_at),
            totals: RootTotals {
                tracks: catalog.tracks.len(),
                duration_ms: catalog.total_duration_ms(),
                bytes: catalog.total_size(),
            },
        })
    })
    .await
}

#[derive(Serialize)]
struct SearchItem {
    kind: &'static str,
    reference: Option<String>,
    name: String,
    context: String,
    found_in: &'static str,
}

fn search_items(catalog: &Catalog, wanted: &str, comments: bool) -> Vec<SearchItem> {
    let mut items: Vec<_> = catalog
        .search(wanted, usize::MAX)
        .into_iter()
        .map(|hit| SearchItem {
            kind: hit.kind.as_str(),
            reference: reference(catalog, hit.kind, hit.id),
            name: hit.name,
            context: hit.detail,
            found_in: "name",
        })
        .collect();
    if comments {
        items.extend(
            catalog
                .matching_comments(wanted)
                .into_iter()
                .filter_map(|(id, comment)| {
                    catalog.track(id).map(|track| SearchItem {
                        kind: "track",
                        reference: reference(catalog, EntityKind::Track, id),
                        name: track.title.clone(),
                        context: comment.to_owned(),
                        found_in: "comment",
                    })
                }),
        );
    }
    items
}

async fn search(
    State(state): State<ApiState>,
    input: Result<Query<Parameters>, QueryRejection>,
    request: Request,
) -> Result<Json<Page<SearchItem>>, ApiError> {
    let (params, window) = parameters(input, &["q", "comments"], request).await?;
    let wanted = required_text(&params)?.to_string();
    let comments = match params.comments.as_deref().unwrap_or("false") {
        "true" => true,
        "false" => false,
        _ => return Err(invalid_query("comments must be true or false")),
    };
    inspect(state, move |state| {
        let guard = state.catalog.blocking_read();
        let catalog = guard.as_ref().ok_or_else(unavailable)?;
        Ok(window.page(search_items(catalog, &wanted, comments), catalog.scanned_at))
    })
    .await
}

fn public_query(expression: &str) -> Result<query::Query, ApiError> {
    let parsed = query::parse_with_part_limit(expression, MAX_QUERY_PARTS)
        .map_err(|failure| invalid_query(failure.to_string()))?;
    let mut pending = vec![&parsed];
    while let Some(part) = pending.pop() {
        match part {
            query::Query::And(parts) | query::Query::Or(parts) => pending.extend(parts),
            query::Query::Not(part) => pending.push(part),
            query::Query::Term(term) => match term.field {
                query::Field::Rating(_)
                | query::Field::Loved(_)
                | query::Field::LovedAnywhere
                | query::Field::AlbumHidden
                | query::Field::Tag(_)
                | query::Field::Note(_)
                | query::Field::Played => {
                    return Err(invalid_query(
                        "personal query fields require authenticated accounts and are not exposed",
                    ));
                }
                query::Field::Lyrics => {
                    return Err(invalid_query(
                        "lyrics queries are not exposed by the catalog API",
                    ));
                }
                query::Field::Title
                | query::Field::Artist
                | query::Field::Album
                | query::Field::Recording
                | query::Field::Work
                | query::Field::Movement
                | query::Field::ReleaseGroup
                | query::Field::AlbumArtist
                | query::Field::Genre
                | query::Field::Label
                | query::Field::Comment
                | query::Field::Path
                | query::Field::Container
                | query::Field::Codec
                | query::Field::Year
                | query::Field::Duration
                | query::Field::Size
                | query::Field::Bitrate
                | query::Field::SampleRate
                | query::Field::BitDepth
                | query::Field::Channels
                | query::Field::Reference
                | query::Field::Member
                | query::Field::Lossless
                | query::Field::Compilation
                | query::Field::Performing
                | query::Field::Credit(_)
                | query::Field::Instrument
                | query::Field::Guest
                | query::Field::CompilationArtist
                | query::Field::Contributor
                | query::Field::Collaborator
                | query::Field::Anything => {}
            },
            query::Query::Manual(_) => {
                return Err(invalid_query(
                    "manual collections require the current-owner endpoint",
                ));
            }
            query::Query::Browse(_) => {
                return Err(invalid_query(
                    "browse collections require the current-owner endpoint",
                ));
            }
            query::Query::All => {}
        }
    }
    Ok(parsed)
}

fn query_items(
    catalog: &Catalog,
    held: &sources::Sources,
    parsed: &query::Query,
    sort: query::Sort,
    window: Window,
) -> Result<Page<TrackItem>, ApiError> {
    let empty_private_data = aede_core::user::UserData::default();
    let context = query::Context::new(catalog, &empty_private_data, "").with_sources(held);
    if let Some((field, value)) = query::unknown_values(parsed, &context).first() {
        return Err(invalid_query(format!("no {field} matches {value:?}")));
    }
    let mut tracks = query::run(parsed, &context);
    query::sort(&mut tracks, sort, &context);
    let total = tracks.len();
    let items = tracks
        .into_iter()
        .skip(window.offset)
        .take(window.limit)
        .filter_map(|id| {
            catalog.track(id).map(|track| TrackItem {
                reference: reference(catalog, EntityKind::Track, id).unwrap_or_default(),
                title: track.title.clone(),
                release: track
                    .release_id
                    .and_then(|id| reference(catalog, EntityKind::Release, id)),
                recording: reference(catalog, EntityKind::Recording, track.recording_id),
                duration_ms: track.duration_ms,
            })
        })
        .collect();
    Ok(Page::new(
        items,
        total,
        window.offset,
        window.limit,
        catalog.scanned_at,
    ))
}

async fn run_query(
    State(state): State<ApiState>,
    input: Result<Query<Parameters>, QueryRejection>,
    request: Request,
) -> Result<Json<Page<TrackItem>>, ApiError> {
    let (params, window) = parameters(input, &["q", "sort"], request).await?;
    let parsed = public_query(required_text(&params)?)?;
    let sort = query::Sort::parse(params.sort.as_deref().unwrap_or("catalog"))
        .map_err(|failure| invalid_query(failure.to_string()))?;
    if matches!(sort.key, query::SortKey::Rating | query::SortKey::Played) {
        return Err(invalid_query("personal sort fields are not exposed"));
    }
    inspect(state, move |state| {
        let guard = state.catalog.blocking_read();
        let catalog = guard.as_ref().ok_or_else(unavailable)?;
        query_items(catalog, &held_sources(state)?, &parsed, sort, window)
    })
    .await
}

#[derive(Serialize)]
struct CountryItem {
    name: String,
    iso_code: Option<String>,
    derived_initials: Option<String>,
    artists: usize,
    tracks: usize,
    duration_ms: u64,
    bytes: u64,
}

#[derive(Serialize)]
struct CountryCoverage {
    artists_total: usize,
    artists_asked: usize,
    artists_with_area: usize,
    artists_without_area: usize,
    places_without_iso_code: usize,
}

#[derive(Serialize)]
struct Countries {
    #[serde(flatten)]
    page: Page<CountryItem>,
    source: &'static str,
    matched_by: Option<&'static str>,
    coverage: CountryCoverage,
}

fn country_rows(
    catalog: &Catalog,
    held: &sources::Sources,
    wanted: Option<&str>,
    window: Window,
) -> Result<Countries, ApiError> {
    let mut places = aede_core::places::countries(catalog, held);
    let known = places.iter().map(|place| place.artists.len()).sum();
    let coverage = CountryCoverage {
        artists_total: catalog.artists.len(),
        artists_asked: aede_core::places::asked_about(catalog, held),
        artists_with_area: known,
        artists_without_area: catalog.artists.len().saturating_sub(known),
        places_without_iso_code: aede_core::places::without_code(&places),
    };
    let matched_by = if let Some(wanted) = wanted {
        let (found, matched) = aede_core::places::find(&places, wanted);
        if found.is_empty() {
            return Err(invalid_query("no known country or area matches q"));
        }
        places = found;
        Some(match matched {
            aede_core::model::TitleMatch::Exact => "exact",
            aede_core::model::TitleMatch::Partial => "partial",
        })
    } else {
        None
    };
    let items = places
        .into_iter()
        .map(|place| {
            let tracks: std::collections::BTreeSet<_> = place
                .artists
                .iter()
                .flat_map(|&id| catalog.tracks_of_artist(id))
                .collect();
            let totals = track_totals(catalog, tracks);
            CountryItem {
                name: place.name,
                iso_code: place.code,
                derived_initials: place.initials,
                artists: place.artists.len(),
                tracks: totals.tracks,
                duration_ms: totals.duration_ms,
                bytes: totals.bytes,
            }
        })
        .collect();
    Ok(Countries {
        page: window.page(items, catalog.scanned_at),
        source: sources::MUSICBRAINZ,
        matched_by,
        coverage,
    })
}

async fn countries(
    State(state): State<ApiState>,
    input: Result<Query<Parameters>, QueryRejection>,
    request: Request,
) -> Result<Json<Countries>, ApiError> {
    let (params, window) = parameters(input, &["q"], request).await?;
    let wanted = params
        .q
        .as_ref()
        .map(|_| required_text(&params).map(str::to_string))
        .transpose()?;
    inspect(state, move |state| {
        let guard = state.catalog.blocking_read();
        let catalog = guard.as_ref().ok_or_else(unavailable)?;
        country_rows(catalog, &held_sources(state)?, wanted.as_deref(), window)
    })
    .await
}

#[derive(Serialize)]
struct YearItem {
    year: u32,
    albums: usize,
    tracks: usize,
    duration_ms: u64,
    bytes: u64,
}

#[derive(Serialize)]
struct Years {
    #[serde(flatten)]
    page: Page<YearItem>,
    albums_total: usize,
    albums_without_year: usize,
    tracks_without_dated_album: usize,
}

fn year_rows(catalog: &Catalog, window: Window) -> Years {
    let mut groups: BTreeMap<u32, (usize, Vec<Id>)> = BTreeMap::new();
    let mut dated_tracks = std::collections::BTreeSet::new();
    let mut albums_without_year = 0;
    for release in &catalog.releases {
        let Some(year) = release.year.filter(|&year| year != 0) else {
            albums_without_year += 1;
            continue;
        };
        let group = groups.entry(year).or_default();
        group.0 += 1;
        group.1.extend(release.track_ids.iter().copied());
        dated_tracks.extend(release.track_ids.iter().copied());
    }
    let items = groups
        .into_iter()
        .map(|(year, (albums, tracks))| {
            let totals = track_totals(catalog, tracks);
            YearItem {
                year,
                albums,
                tracks: totals.tracks,
                duration_ms: totals.duration_ms,
                bytes: totals.bytes,
            }
        })
        .collect();
    Years {
        page: window.page(items, catalog.scanned_at),
        albums_total: catalog.releases.len(),
        albums_without_year,
        tracks_without_dated_album: catalog.tracks.len().saturating_sub(dated_tracks.len()),
    }
}

async fn years(
    State(state): State<ApiState>,
    input: Result<Query<Parameters>, QueryRejection>,
    request: Request,
) -> Result<Json<Years>, ApiError> {
    let (_, window) = parameters(input, &[], request).await?;
    inspect(state, move |state| {
        let guard = state.catalog.blocking_read();
        let catalog = guard.as_ref().ok_or_else(unavailable)?;
        Ok(year_rows(catalog, window))
    })
    .await
}

#[cfg(test)]
#[path = "inspection_tests.rs"]
mod tests;
