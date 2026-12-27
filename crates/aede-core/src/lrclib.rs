//! Asking LRCLIB for the words, and reading what it answers.
//!
//! No socket here, exactly as in [`crate::musicbrainz`]: this builds addresses
//! and reads answers. Waiting between requests belongs to the optional HTTP
//! client, available with the `fetch` feature. This module can therefore be
//! tested against canned text without network access.
//!
//! # Identify yourself
//!
//! This program sends the same honest `User-Agent` it sends
//! MusicBrainz, and shares its throttle: being slower than a free service
//! requires is never the wrong mistake.

use crate::json::Json;
use crate::url::encode_component;

/// Where the service lives.
pub const WEB_SERVICE: &str = "https://lrclib.net/api";

/// What the service had for one track.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    /// Words, timed or not.
    Words(Words),
    /// The service knows this recording and says it has no words at all.
    ///
    /// **Not the same as not knowing**, and the distinction is the reason this
    /// is a variant rather than an empty [`Words`]: an instrumental is a
    /// finished question, and telling a reader "no lyrics found" about one
    /// would send them looking for a fault that is not there.
    Instrumental,
    /// The service has nothing for this track.
    Nothing,
}

/// The words themselves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Words {
    /// The text, in the form it will be written to disk.
    pub text: String,
    /// Whether the text carries timings.
    ///
    /// The service holds both forms and they are two different things to a
    /// reader: one is a page to read, the other is a file a player can follow.
    /// The synced form is preferred where there is one, and this says which was
    /// taken so the run can report it rather than leave it to be discovered.
    pub synced: bool,
}

impl Words {
    /// Read actual cues rather than trusting a provider's field name; refuse oversized text.
    pub fn parse(text: String) -> Option<Self> {
        if text
            .len()
            .saturating_add(usize::from(!text.ends_with('\n')))
            > crate::lyrics::MAX_INPUT_BYTES
        {
            return None;
        }
        let lines = crate::lyrics::parse_complete(&text, crate::lyrics::MAX_TEXT_BYTES).ok()?;
        if lines.is_empty() {
            return None;
        }
        Some(Self {
            synced: lines.iter().any(|line| line.at_ms.is_some()),
            text,
        })
    }
}

/// The address that asks about one track.
///
/// **Four criteria, and only two of them are the service's requirement.** A
/// live answer to `artist_name` and `track_name` alone came back `200`, so the
/// album and the length are *this program's* insistence rather than LRCLIB's:
/// a song has a studio take, a live one and three covers, they share a title,
/// and the length is what tells them apart. Both are things this catalog holds
/// exactly — the duration is measured on the stream rather than read from a
/// tag — so asking the narrow question costs nothing and answers about this
/// recording.
///
/// An empty album is **left out of the address** rather than sent empty. The
/// two are different questions: an omitted parameter asks with one criterion
/// fewer, where `album_name=` states that the album is called nothing. Only the
/// first has been seen to work, and inventing the behaviour of the second is
/// exactly what a checked answer is for.
pub fn get_url(artist: &str, title: &str, album: &str, duration_secs: u64) -> String {
    let mut url = format!(
        "{WEB_SERVICE}/get?artist_name={}&track_name={}",
        encode_component(artist),
        encode_component(title)
    );
    if !album.trim().is_empty() {
        url.push_str(&format!("&album_name={}", encode_component(album)));
    }
    url.push_str(&format!("&duration={duration_secs}"));
    url
}

/// Reads what the service answered.
///
/// The synced form wins where there is one, because it is the richer of the
/// two: [`crate::lyrics::parse`] reads it into lines that carry their timings,
/// and a reader who only wants the words gets them from the same lines with the
/// timings dropped. Taking the plain form when a timed one exists would throw
/// away something that cannot be recovered.
///
/// A non-instrumental answer whose text is empty or only LRC metadata is
/// [`Found::Nothing`]: a record with no words in it is not an answer about the
/// words. Use [`read_checked`] at the network boundary to distinguish that from
/// a malformed success body.
pub fn read(value: &Json) -> Found {
    // Asked before the text, because it is an answer *about* the absence of
    // text and would otherwise be read as a service that failed to have any.
    if value.field_optional_bool("instrumental") == Some(true) {
        return Found::Instrumental;
    }
    let mut plain = None;
    for field in ["syncedLyrics", "plainLyrics"] {
        if let Some(words) = value.field_str(field).and_then(Words::parse) {
            if words.synced {
                return Found::Words(words);
            }
            if plain.is_none() {
                plain = Some(words);
            }
        }
    }
    if let Some(words) = plain {
        return Found::Words(words);
    }
    Found::Nothing
}

/// Reads a service response, refusing missing or wrongly typed answer fields.
///
/// A successful LRCLIB body carries a boolean `instrumental` and both lyric
/// fields, each either a string or null. An empty but correctly typed answer
/// is [`Found::Nothing`]; an error object is refused rather than counted as an
/// ordinary miss. HTTP 404 must be handled by the caller before this parser.
pub fn read_checked(value: &Json) -> Result<Found, String> {
    validate_answer(value)?;
    Ok(read(value))
}

pub(crate) fn validate_answer(value: &Json) -> Result<(), String> {
    let instrumental = value
        .field_optional_bool("instrumental")
        .ok_or("LRCLIB returned no valid instrumental flag")?;
    for field in ["plainLyrics", "syncedLyrics"] {
        match value.get(field) {
            Some(Json::Str(text)) if instrumental => {
                if text.len() > crate::lyrics::MAX_INPUT_BYTES {
                    return Err("LRCLIB returned oversized text for an instrumental".into());
                }
                let lines = crate::lyrics::parse_complete(text, crate::lyrics::MAX_TEXT_BYTES)
                    .map_err(|_| "LRCLIB returned unreadable text for an instrumental")?;
                if lines.iter().any(|line| !line.text.trim().is_empty()) {
                    return Err("LRCLIB returned lyric words for an instrumental".into());
                }
            }
            Some(Json::Str(_) | Json::Null) => {}
            _ => return Err(format!("LRCLIB returned no valid {field} field")),
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "lrclib_tests.rs"]
mod tests;
