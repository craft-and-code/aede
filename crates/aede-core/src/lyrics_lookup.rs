//! Pure signatures and conservative selection for explicit synchronized lyrics retrieval.
use crate::{
    json::Json,
    lrclib::{self, Found, Words},
    url::encode_component,
};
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
        .take(20)
        .filter_map(|row| read_candidate(row, query))
        .collect();
    let album = key(query.album);
    matches.sort_by_key(|row| {
        (
            album.is_empty() || key(&row.album) != album,
            (row.duration_secs * 1000).abs_diff(query.duration_ms),
            row.id,
        )
    });
    let mut unique: Vec<Candidate> = Vec::new();
    let mut timelines = Vec::new();
    for row in matches {
        let timeline = crate::lyrics::parse(&row.words.text);
        if !unique.iter().any(|seen| seen.id == row.id) && !timelines.contains(&timeline) {
            timelines.push(timeline);
            unique.push(row);
        }
    }
    unique
}

/// Validate one lyrics record from either the search or the direct lookup.
pub fn read_candidate(row: &Json, query: &Query<'_>) -> Option<Candidate> {
    let id = row
        .field_u64("id")
        .filter(|id| (1..=9_007_199_254_740_991).contains(id))?;
    let (duration_ms, words) = compatible(row, query)?;
    Some(Candidate {
        id,
        album: row.field_str("albumName").unwrap_or_default(),
        duration_secs: (duration_ms + 500) / 1000,
        words,
    })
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
    let found = lrclib::read_checked(value)?;
    let duration = if ["artistName", "trackName", "duration"]
        .iter()
        .any(|field| value.get(field).is_some())
    {
        matching_duration(value, query)
            .ok_or("LRCLIB returned a different or unreadable track signature")?
    } else {
        query.duration_ms
    };
    let end = if query.duration_ms == 0 {
        duration
    } else {
        duration.min(query.duration_ms)
    }
    .saturating_add(2000);
    match found {
        Found::Words(words)
            if words.synced
                && crate::lyrics::parse(&words.text)
                    .iter()
                    .any(|line| line.at_ms.is_some_and(|at| at > end)) =>
        {
            Ok(value
                .field_str("plainLyrics")
                .and_then(Words::parse)
                .filter(|words| !words.synced)
                .map_or(Found::Nothing, Found::Words))
        }
        found => Ok(found),
    }
}

/// Keep plain lyrics from a matching record when its synchronized text is unusable.
pub fn read_plain(value: &Json, query: &Query<'_>) -> Option<Words> {
    matching_duration(value, query)?;
    Words::parse(value.field_str("plainLyrics")?).filter(|words| !words.synced)
}

fn compatible(candidate: &Json, query: &Query<'_>) -> Option<(u64, Words)> {
    let duration_ms = matching_duration(candidate, query)?;
    let Found::Words(words) = lrclib::read_checked(candidate).ok()? else {
        return None;
    };
    let end = if query.duration_ms == 0 {
        duration_ms
    } else {
        query.duration_ms.min(duration_ms)
    };
    Some((duration_ms, timed(words, end)?))
}

fn timed(words: Words, duration_ms: u64) -> Option<Words> {
    if !words.synced {
        return None;
    }
    let end = duration_ms.saturating_add(2000);
    let lines = crate::lyrics::parse(&words.text);
    (lines
        .iter()
        .any(|line| line.at_ms.is_some() && !line.text.trim().is_empty())
        && lines
            .iter()
            .all(|line| line.at_ms.is_none_or(|at| at <= end)))
    .then_some(words)
}
/// Select real timed cues only from matching title/performer and a duration within two seconds.
/// A matching release wins over a different edition; live/remix qualifiers are never discarded.
pub fn read_search(value: &Json, query: &Query<'_>) -> Option<Words> {
    value
        .as_arr()?
        .iter()
        .take(20)
        .filter_map(|candidate| {
            let (_, words) = compatible(candidate, query)?;
            let same_album = candidate
                .field_str("albumName")
                .is_some_and(|album| key(&album) == key(query.album));
            Some((same_album, words))
        })
        .max_by_key(|(same, _)| *same)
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
