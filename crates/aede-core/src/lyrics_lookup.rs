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
    /// Measured duration, in whole seconds.
    pub duration_secs: u64,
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
            self.duration_secs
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
fn timed(words: Words, query: &Query<'_>) -> Option<Words> {
    if !words.synced {
        return None;
    }
    let end = query.duration_secs.saturating_add(2).saturating_mul(1000);
    crate::lyrics::parse(&words.text)
        .iter()
        .all(|line| line.at_ms.is_none_or(|at| at <= end))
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
            if key(&candidate.field_str("artistName")?) != key(query.artist)
                || key(&candidate.field_str("trackName")?) != key(query.title)
            {
                return None;
            }
            let duration = candidate.get("duration")?.as_f64()?;
            if !duration.is_finite() || (duration - query.duration_secs as f64).abs() > 2.0 {
                return None;
            }
            let Found::Words(words) = lrclib::read_checked(candidate).ok()? else {
                return None;
            };
            let words = timed(words, query)?;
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
    timed(Words::parse(value.field_str("lyrics")?)?, query)
}
#[cfg(test)]
#[path = "lyrics_lookup_tests.rs"]
mod tests;
