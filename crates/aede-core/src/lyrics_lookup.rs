//! Pure signatures and conservative selection for explicit synchronized lyrics retrieval.
use crate::{
    json::Json,
    lrclib::{self, Found, Words},
    url::encode_component,
};
use std::collections::BTreeMap;

const SEARCH_LIMIT: usize = 20;

/// The complete catalog signature; alternate versions must retain title qualifiers and duration.
pub struct Query<'a> {
    /// Credited performer.
    pub artist: &'a str,
    /// Track title, including live/remix qualifiers.
    pub title: &'a str,
    /// Release title, used to rank otherwise compatible candidates.
    pub album: &'a str,
    /// Matching duration in milliseconds, or zero when it cannot be established.
    pub duration_ms: u64,
}
impl Query<'_> {
    /// Search LRCLIB without restricting the release; validate returned signatures locally.
    pub fn search_url(&self) -> String {
        format!(
            "{}/search?artist_name={}&track_name={}",
            lrclib::WEB_SERVICE,
            encode_component(self.artist),
            encode_component(self.title)
        )
    }
    /// Public line-synchronized cache. Cache misses can require credentials and remain optional.
    pub fn better_url(&self) -> String {
        format!(
            "https://api.betterlyrics.org/kugou/getLyrics?s={}&a={}&al={}&d={}",
            encode_component(self.title),
            encode_component(self.artist),
            encode_component(self.album),
            self.duration_ms / 1000
        )
    }
}
fn key(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Check the search rows that can participate in selection before reporting a miss.
/// A well-formed record for another song is still a valid search result.
pub fn validate_search(value: &Json) -> Result<(), String> {
    let rows = value
        .as_arr()
        .ok_or("LRCLIB returned an unreadable search result")?;
    let mut by_id = BTreeMap::new();
    for (index, row) in rows.iter().take(SEARCH_LIMIT).enumerate() {
        let valid_name = |field| {
            row.get(field)
                .and_then(Json::as_str)
                .is_some_and(|name| !name.trim().is_empty())
        };
        let valid_album = matches!(row.get("albumName"), None | Some(Json::Null | Json::Str(_)));
        let id = candidate_id(row);
        let valid_id = matches!(row.get("id"), None | Some(Json::Null)) || id.is_some();
        if !valid_name("artistName")
            || !valid_name("trackName")
            || !row
                .get("duration")
                .and_then(Json::as_f64)
                .is_some_and(|seconds| seconds.is_finite() && seconds >= 0.0)
            || !valid_album
            || !valid_id
            || lrclib::validate_answer(row).is_err()
        {
            return Err(format!(
                "LRCLIB returned an unreadable search record at position {}",
                index + 1
            ));
        }
        if let Some(id) = id
            && let Some(previous) = by_id.insert(id, row)
            && previous != row
        {
            return Err(format!(
                "LRCLIB returned conflicting search records for ID {id}"
            ));
        }
    }
    Ok(())
}

/// One compatible timed LRCLIB entry. Only its catalogue metadata is offered to clients.
#[derive(Debug, PartialEq)]
pub struct Candidate {
    /// Stable LRCLIB entry identifier.
    pub id: u64,
    /// Edition named by the provider.
    pub album: String,
    /// Provider duration, rounded to seconds.
    pub duration_secs: u64,
    /// Actual line timestamps, checked against the accepted duration.
    pub words: Words,
}

/// Compatible timed versions in display order. An unknown duration permits
/// offering a choice, but cannot justify an automatic selection.
pub fn candidates(value: &Json, query: &Query<'_>) -> Vec<Candidate> {
    let mut matches: Vec<_> = value
        .as_arr()
        .into_iter()
        .flatten()
        .take(SEARCH_LIMIT)
        .filter_map(|row| measured_candidate(row, query))
        .collect();
    let album = key(query.album);
    matches.sort_by_key(|(candidate, duration_ms)| {
        (
            preference(&candidate.album, *duration_ms, &album, query.duration_ms),
            candidate.id,
        )
    });
    let mut unique: Vec<Candidate> = Vec::new();
    let mut timelines = Vec::new();
    for (row, _) in matches {
        let mut timeline = crate::lyrics::parse(&row.words.text);
        timeline.retain(|line| line.at_ms.is_some());
        // Playback orders different timestamps while retaining the source
        // order of lines that appear together.
        timeline.sort_by_key(|line| line.at_ms);
        if !unique.iter().any(|seen| seen.id == row.id) && !timelines.contains(&timeline) {
            timelines.push(timeline);
            unique.push(row);
        }
    }
    unique
}

/// Validate one lyrics record from either the search or the direct lookup.
pub fn read_candidate(row: &Json, query: &Query<'_>) -> Option<Candidate> {
    measured_candidate(row, query).map(|(candidate, _)| candidate)
}

fn candidate_id(row: &Json) -> Option<u64> {
    row.field_u64("id")
        .filter(|id| (1..=9_007_199_254_740_991).contains(id))
}

fn measured_candidate(row: &Json, query: &Query<'_>) -> Option<(Candidate, u64)> {
    let id = candidate_id(row)?;
    let (duration_ms, words) = compatible(row, query)?;
    Some((
        Candidate {
            id,
            album: row.field_str("albumName").unwrap_or_default(),
            duration_secs: (duration_ms + 500) / 1000,
            words,
        },
        duration_ms,
    ))
}

fn preference(
    album: &str,
    duration_ms: u64,
    album_key: &str,
    expected_duration_ms: u64,
) -> (bool, u64) {
    let difference = if expected_duration_ms == 0 {
        0
    } else {
        duration_ms.abs_diff(expected_duration_ms)
    };
    (!album_key.is_empty() && key(album) != album_key, difference)
}

fn matching_duration(candidate: &Json, query: &Query<'_>) -> Option<u64> {
    if key(&candidate.field_str("artistName")?) != key(query.artist)
        || key(&candidate.field_str("trackName")?) != key(query.title)
    {
        return None;
    }
    let duration = candidate.get("duration")?.as_f64()?;
    if !(1.0..=86400.0).contains(&duration) {
        return None;
    }
    let duration_ms = (duration * 1000.0).round() as u64;
    if query.duration_ms > 0 && duration_ms.abs_diff(query.duration_ms) > 2000 {
        return None;
    }
    Some(duration_ms)
}

/// Check direct answers too: supplied signatures must match and cues must fit.
/// Legacy bodies without signature fields retain their requested-track identity.
pub fn read_direct(value: &Json, query: &Query<'_>) -> Result<Found, String> {
    lrclib::validate_answer(value)?;
    let duration = if ["artistName", "trackName", "duration"]
        .iter()
        .any(|field| value.get(field).is_some())
    {
        matching_duration(value, query)
            .ok_or("LRCLIB returned a different or unreadable track signature")?
    } else {
        query.duration_ms
    };
    let duration = if query.duration_ms == 0 {
        duration
    } else {
        duration.min(query.duration_ms)
    };
    if value.field_bool("instrumental") {
        return Ok(Found::Instrumental);
    }

    let mut plain = None;
    let mut clearing = None;
    for words in answer_fields(value) {
        if !words.synced {
            plain.get_or_insert(words);
        } else if let Some(lines) = fitting_timeline(&words, duration) {
            if has_timed_words(&lines) {
                return Ok(Found::Words(words));
            }
            clearing.get_or_insert(words);
        }
    }
    Ok(plain.or(clearing).map_or(Found::Nothing, Found::Words))
}

/// Keep plain lyrics from a matching record when its synchronized text is unusable.
pub fn read_plain(value: &Json, query: &Query<'_>) -> Option<Words> {
    matching_duration(value, query)?;
    plain_words(value)
}

fn plain_words(value: &Json) -> Option<Words> {
    ["plainLyrics", "syncedLyrics"]
        .into_iter()
        .find_map(|field| Words::parse(value.field_str(field)?).filter(|words| !words.synced))
}

fn answer_fields(value: &Json) -> impl Iterator<Item = Words> + '_ {
    ["syncedLyrics", "plainLyrics"]
        .into_iter()
        .filter_map(|field| Words::parse(value.field_str(field)?))
}

fn compatible(candidate: &Json, query: &Query<'_>) -> Option<(u64, Words)> {
    let duration_ms = matching_duration(candidate, query)?;
    lrclib::validate_answer(candidate).ok()?;
    if candidate.field_bool("instrumental") {
        return None;
    }
    let end = if query.duration_ms == 0 {
        duration_ms
    } else {
        query.duration_ms.min(duration_ms)
    };
    let words = answer_fields(candidate).find_map(|words| timed(words, end))?;
    Some((duration_ms, words))
}

fn timed(words: Words, duration_ms: u64) -> Option<Words> {
    has_timed_words(&fitting_timeline(&words, duration_ms)?).then_some(words)
}

fn fitting_timeline(words: &Words, duration_ms: u64) -> Option<Vec<crate::lyrics::Line>> {
    let end = duration_ms.saturating_add(2000);
    if !words.synced {
        return None;
    }
    let lines = crate::lyrics::parse(&words.text);
    lines
        .iter()
        .all(|line| line.at_ms.is_none_or(|at| at <= end))
        .then_some(lines)
}

fn has_timed_words(lines: &[crate::lyrics::Line]) -> bool {
    lines
        .iter()
        .any(|line| line.at_ms.is_some() && !line.text.trim().is_empty())
}

/// Whether retrieved lyrics have visible timed text as well as a timeline.
/// Clearing cues alone remain usable when no better result is available.
pub fn has_timed_text(words: &Words) -> bool {
    words.synced && has_timed_words(&crate::lyrics::parse(&words.text))
}

/// Select real timed cues only from matching title/performer and a duration within two seconds.
/// Prefer the matching release and the closest measured duration.
pub fn read_search(value: &Json, query: &Query<'_>) -> Option<Words> {
    if query.duration_ms == 0 {
        return None;
    }
    let album_key = key(query.album);
    value
        .as_arr()?
        .iter()
        .take(SEARCH_LIMIT)
        .filter_map(|candidate| {
            let (duration_ms, words) = compatible(candidate, query)?;
            let album = candidate
                .get("albumName")
                .and_then(Json::as_str)
                .unwrap_or_default();
            let rank = preference(album, duration_ms, &album_key, query.duration_ms);
            Some(((rank, candidate_id(candidate).unwrap_or(u64::MAX)), words))
        })
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, words)| words)
}
/// Read the documented Kugou LRC projection, requiring actual cues within the track duration.
pub fn read_better(value: &Json, query: &Query<'_>) -> Option<Words> {
    if value.field_str("provider")?.to_lowercase() != "kugou" {
        return None;
    }
    timed(Words::parse(value.field_str("lyrics")?)?, query.duration_ms)
}
#[cfg(test)]
#[path = "lyrics_lookup_tests.rs"]
mod tests;
