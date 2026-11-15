//! Owner-private Home projections distinguish durable counters from retained event evidence.
use crate::{
    model::{Catalog, EntityKind},
    user::{EntityRef, UserData},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
#[path = "home_statistics_index.rs"]
mod index;
#[path = "home_statistics_summary.rs"]
mod summary;
#[path = "home_statistics_time.rs"]
mod time;
use index::{Index, Metric};
/// Bounded widget selections; local days use an explicit fixed UTC offset, never server locale.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Options {
    /// Top albums, measured as visits to their tracks: 5, 10, 25, 50 or 100; legacy 20 remains accepted.
    pub albums_limit: usize,
    /// Top tracks: 5, 10, 25, 50 or 100; legacy 20 remains accepted.
    pub tracks_limit: usize,
    /// Top artists: 5, 10, 25, 50 or 100; legacy 20 remains accepted.
    pub artists_limit: usize,
    /// Top distinct genres, from 1 through 20.
    pub genres_limit: usize,
    /// Current client UTC offset, between -840 and +840 minutes.
    pub timezone_offset_minutes: i16,
    /// Optional IANA zone; civil-day boundaries take precedence over the fixed fallback offset.
    pub timezone: Option<String>,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            albums_limit: 10,
            tracks_limit: 10,
            artists_limit: 10,
            genres_limit: 10,
            timezone_offset_minutes: 0,
            timezone: None,
        }
    }
}
impl Options {
    /// Refuse unsupported widget sizes and timezone offsets rather than silently clamp them.
    pub fn valid(&self) -> bool {
        matches!(self.albums_limit, 5 | 10 | 20 | 25 | 50 | 100)
            && matches!(self.tracks_limit, 5 | 10 | 20 | 25 | 50 | 100)
            && matches!(self.artists_limit, 5 | 10 | 20 | 25 | 50 | 100)
            && (1..=20).contains(&self.genres_limit)
            && (-840..=840).contains(&self.timezone_offset_minutes)
            && self.timezone.as_ref().is_none_or(|name| {
                !name.is_empty() && name.len() <= 128 && jiff::tz::TimeZone::get(name).is_ok()
            })
    }
}
/// Compute one authenticated owner's report without IO, mutation, decoding or public-cache state.
/// Historical mixed counts are never converted to guessed durations or complete-album visits.
pub fn report(
    catalog: &Catalog,
    data: &UserData,
    owner: &str,
    account_created_at: Option<u64>,
    now: u64,
    options: Options,
) -> Result<Value, &'static str> {
    if !options.valid() {
        return Err("invalid home statistics options");
    }
    let index = Index::new(catalog);
    let mut tracks = BTreeMap::<EntityRef, Metric>::new();
    for count in data.counts.iter().filter(|row| row.owner == owner) {
        let metric = tracks.entry(count.track.clone()).or_default();
        metric.visits = metric.visits.max(u64::from(count.count));
        metric.completed = metric.completed.max(u64::from(count.completed_count));
        metric.last_at = metric.last_at.max(count.last_played);
        metric.known_ms = metric.known_ms.max(count.native_ms.unwrap_or(0));
        metric.complete = count.native_count.is_some() && count.native_ms.is_some();
        metric.native_visits = count.native_count.map(u64::from);
    }
    let plays: Vec<_> = data
        .plays
        .iter()
        .filter(|play| play.owner == owner)
        .collect();
    for play in &plays {
        let metric = tracks.entry(play.track.clone()).or_default();
        metric.retained_ms = metric.retained_ms.saturating_add(play.ms_played);
        metric.retained_visits += 1;
        metric.last_at = metric.last_at.max(play.at);
        if play.completed && play.at > 0 {
            metric.last_completed_at = Some(metric.last_completed_at.unwrap_or(0).max(play.at));
        }
    }
    for metric in tracks.values_mut() {
        metric.complete &= metric
            .native_visits
            .is_some_and(|count| count >= metric.retained_visits)
            && metric.known_ms >= metric.retained_ms;
        metric.known_ms = metric.known_ms.max(metric.retained_ms);
        metric.visits = metric.visits.max(metric.retained_visits);
    }
    let mut completed_tracks = crate::listening::completed_tracks(data, owner);
    let mut proof_dates = BTreeMap::<_, u64>::new();
    for (reference, at) in crate::listen_later::completion_times(catalog, data, owner) {
        if at > 0
            && let Some(release) = index
                .tracks
                .get(&reference)
                .and_then(|track| track.release_id)
        {
            let date = proof_dates.entry(release).or_default();
            *date = (*date).max(at);
        }
        completed_tracks.insert(reference);
    }
    let mut albums = BTreeMap::new();
    let mut artists = BTreeMap::new();
    let mut genres = BTreeMap::new();
    let mut unresolved_visits = 0u64;
    for (reference, metric) in &tracks {
        if metric.visits == 0 {
            continue;
        }
        let Some(track) = index.tracks.get(reference) else {
            unresolved_visits = unresolved_visits.saturating_add(metric.visits);
            continue;
        };
        if let Some(release) = track.release_id {
            index::add(&mut albums, release, metric);
        }
        for artist in index.artists_of(track) {
            index::add(&mut artists, artist, metric);
        }
        for genre in index.genres_of(track) {
            index::add(&mut genres, genre, metric);
        }
    }
    let completed = crate::listening::albums_with_completed_tracks(catalog, &completed_tracks);
    let mut completed_albums: Vec<_> = completed
        .iter()
        .filter_map(|id| {
            let release = catalog.release(*id)?;
            let reference = EntityRef::of(catalog, EntityKind::Release, *id)?;
            let at = albums
                .get(id)
                .and_then(|metric| metric.last_completed_at)
                .max(proof_dates.get(id).copied());
            Some((at, release.title.clone(), reference.to_token()))
        })
        .collect();
    completed_albums.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| crate::text::normalize(&a.1).cmp(&crate::text::normalize(&b.1)))
            .then(a.2.cmp(&b.2))
    });
    let completed_items: Vec<_> = completed_albums.into_iter().take(options.albums_limit).map(|(at,title,reference)| json!({"reference":reference,"title":title,"completed":true,"last_completed_track_at":at})).collect();
    let latest = |compilation: bool| {
        plays.iter().rev().filter(|play|play.at>0 && play.at<=now && play.ms_played>0).find_map(|play|{
        let track=index.tracks.get(&play.track)?;let release=catalog.release(track.release_id?)?;
        if release.is_compilation!=compilation{return None;}
        Some(json!({"reference":EntityRef::of(catalog,EntityKind::Release,release.id)?.to_token(),"title":release.title,"last_played_at":play.at}))
    })
    };
    let last_album = latest(false);
    let last_compilation = latest(true);
    let checked_sum = |values: Vec<u64>| {
        values
            .into_iter()
            .try_fold(0u64, |sum, value| {
                sum.checked_add(value).filter(|sum| *sum < (1u64 << 53))
            })
            .ok_or("listening duration exceeds exact JSON range")
    };
    let retained_ms = checked_sum(plays.iter().map(|play| play.ms_played).collect())?;
    let counter_ms = checked_sum(tracks.values().map(|metric| metric.known_ms).collect())?;
    let bucket_ms = checked_sum(
        data.native_buckets
            .iter()
            .filter(|row| row.owner == owner)
            .map(|row| row.ms)
            .collect(),
    )?;
    let bucket_visits = checked_sum(
        data.native_buckets
            .iter()
            .filter(|row| row.owner == owner)
            .map(|row| row.visits)
            .collect(),
    )?;
    let known_ms = counter_ms.max(bucket_ms);
    let native_events = data
        .counts
        .iter()
        .filter(|row| row.owner == owner)
        .try_fold(0u64, |sum, row| Some(sum + u64::from(row.native_count?)));
    let complete = tracks.values().all(|metric| metric.complete)
        && counter_ms >= bucket_ms
        && native_events.is_some_and(|count| count >= bucket_visits);
    let oldest = plays.first().map(|play| play.at);
    let retained_scrobbles = data
        .scrobbles
        .iter()
        .filter(|row| row.owner == owner)
        .count();
    let external = |kind| {
        crate::user::external::top(data,owner,kind,5).into_iter().map(|row| json!({"key":row.key,"title":row.title,"duration_ms":row.duration_ms,"listens":row.listens,"last_at":row.last_at})).collect::<Vec<_>>()
    };
    Ok(json!({
        "version":1,"account_created_at":account_created_at,"generated_at":now,"scanned_at":catalog.scanned_at,"timezone_offset_minutes":options.timezone_offset_minutes,"timezone":options.timezone.as_deref(),
        "semantics":{"ranking_metric":"track_visits_including_client_scrobbles","duration_metric":"recorded_native_history","artist_attribution":"principal_album_artist_else_track_performers","genre_attribution":"distinct_track_release_recording_and_selected_artist_genres","completed_albums":"all_track_placements_completed_across_sessions","daily_attribution":"native_visit_start_day","native_history_evidence":"acknowledged_playback_or_client_history_declaration"},
        "coverage":{"retained_native_events":plays.len(),"retained_scrobbles":retained_scrobbles,"native_history_limit":crate::user::HISTORY_LIMIT,"oldest_retained_at":oldest,"native_duration_complete":complete,"unresolved_track_visits":unresolved_visits,"completed_album_count":completed.len(),"native_buckets_since":data.native_coverage.iter().find(|row|row.owner==owner).and_then(|row|row.since),"native_bucket_limit":crate::user::NATIVE_BUCKET_LIMIT},
        "duration":{"recorded_native_ms":if complete {Some(known_ms)} else {None},"known_native_ms":known_ms,"retained_native_ms":retained_ms,"since_account_creation_ms":Value::Null,"coverage":if complete {"complete_recorded_history"} else {"partial"}},
        "top_albums":index::rank(catalog,EntityKind::Release,&albums,options.albums_limit),
        "top_tracks":index::rank_tracks(&index,&tracks,options.tracks_limit),
        "top_artists":index::rank(catalog,EntityKind::Artist,&artists,options.artists_limit),
        "top_genres":index::rank(catalog,EntityKind::Genre,&genres,options.genres_limit),
        "last_album":last_album,"last_compilation":last_compilation,"completed_albums":completed_items,
        "personal_summary":summary::summary(&index,data,owner,&tracks,albums.len(),artists.len(),completed.len()),
        "daily":time::days(data,owner,&plays,now,&options,account_created_at,native_events)?,
        "external":{"radios":external("radio"),"podcasts":external("podcast"),"client_declared":true}
    }))
}
#[cfg(test)]
#[path = "home_statistics_tests.rs"]
mod tests;
