//! Fanart.tv music artwork: artist portraits, logos, banners and backgrounds,
//! album covers and disc art, plus record-label logos.
//!
//! Deliberately **no network**, like [`crate::acoustid`] and
//! [`crate::musicbrainz`]: this module builds the address to ask and reads
//! the answer somebody else fetched.
//!
//! # Second for a portrait, only, for a logo
//!
//! [`crate::wikipedia::portrait_file`] is asked before this for a portrait —
//! a Commons image is reached through the identifier MusicBrainz already
//! gave, and Commons hosts nothing whose licence is not stated. Fanart.tv is
//! user-submitted: `fetch --portraits` uses it only where Wikidata has
//! nothing, and the record it leaves says which service actually answered, so
//! a reader who cares about that distinction can tell — see [`SOURCE`].
//!
//! A logo has no such alternative to try first: Wikidata states no logo claim
//! for an artist, so `fetch --logos` asks Fanart.tv directly, under its own
//! record name — see [`LOGO_SOURCE`]. A banner rides the very same request:
//! `fetch --logos --banners` reads [`banner_url`] out of the answer already
//! fetched for the logo, rather than asking twice for one artist.
//!
//! # Indexed by the identifier that never needed a search
//!
//! Unlike AcoustID, which is shown a fingerprint and has to guess which
//! recording it is, Fanart.tv is asked about an artist **by MusicBrainz
//! identifier** — the same one every artist record in `sources.json` already
//! carries. There is nothing to score and nothing to arbitrate: the answer is
//! either this artist's images or none.

use crate::json::Json;
use crate::url::encode_component;

/// The name records from this service carry in `sources.json`.
pub const SOURCE: &str = "fanarttv";

/// Base address of the service.
pub const WEB_SERVICE: &str = "https://webservice.fanart.tv/v3.2/music";

/// The name a logo is stored under — not [`SOURCE`], though the same request
/// answers both.
///
/// A portrait and a logo are two different claims about the same artist,
/// fetched by `fetch --portraits` and `fetch --logos` on their own schedules,
/// and a record that carried both could not be re-fetched for one without
/// silently dropping the other — `Sources::set` replaces a record whole, it
/// does not merge fields into it. Keeping them as two records under two names
/// is what lets each pass redo its own work without undoing the other's — the
/// same reasoning, and the same fix, as [`crate::wikipedia::PORTRAIT_SOURCE`].
pub const LOGO_SOURCE: &str = "fanarttv-logo";

/// The separate source record for a record label's logo.
pub const LABEL_LOGO_SOURCE: &str = "fanarttv-label-logo";

/// The legacy record left after the complete Fanart.tv artwork pass inspected
/// an artist or album before artwork families became independently selectable.
/// Kept so those completed passes are not needlessly repeated.
pub const ARTWORK_SOURCE: &str = "fanarttv-artwork";

/// The completion record for Fanart.tv artist portraits.
pub const PORTRAIT_ARTWORK_SOURCE: &str = "fanarttv-artwork-portrait";

/// The completion record for Fanart.tv artist backgrounds.
pub const BACKGROUND_SOURCE: &str = "fanarttv-artwork-background";

/// The completion record for Fanart.tv artist banners.
pub const BANNER_SOURCE: &str = "fanarttv-artwork-banner";

/// The completion record for Fanart.tv album covers.
pub const ALBUM_COVER_SOURCE: &str = "fanarttv-artwork-album-cover";

/// The completion record for Fanart.tv disc artwork.
pub const CDART_SOURCE: &str = "fanarttv-artwork-cdart";

/// The environment variable holding the application key.
///
/// Free to register, and not shipped with Aède for the reason
/// [`crate::acoustid::KEY_VARIABLE`] gives: a key baked into an open-source
/// binary is a key every copy shares, and the quota with it.
pub const KEY_VARIABLE: &str = "AEDE_FANARTTV_KEY";

/// The key this machine holds, when it holds one.
///
/// Read once, at the edge, and carried in — the same discipline
/// [`crate::acoustid::key`] follows, for the same reason: a value read from
/// the process environment inside the pass that needs it cannot be handed a
/// different answer by a test.
pub fn key() -> Option<String> {
    std::env::var(KEY_VARIABLE)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// How long to wait between requests.
///
/// Fanart.tv states no published limit; this keeps to the same one request a
/// second the rest of Aède treats as the polite default rather than assume a
/// service that has not asked for restraint wants none.
pub const REQUEST_INTERVAL: std::time::Duration = std::time::Duration::from_millis(1000);

/// Where to ask about one artist.
pub fn lookup_url(mbid: &str, key: &str) -> String {
    format!(
        "{WEB_SERVICE}/{}?api_key={}",
        encode_component(mbid),
        encode_component(key)
    )
}

/// Where to ask about one record label, by its MusicBrainz label identifier.
pub fn label_lookup_url(mbid: &str, key: &str) -> String {
    format!(
        "{WEB_SERVICE}/labels/{}?api_key={}",
        encode_component(mbid),
        encode_component(key)
    )
}

/// Refuses a response whose identity does not match the artist requested.
///
/// Fanart.tv v3.2 guarantees `mbid_id` on artist answers. Without this guard,
/// an error object or a changed response shape reads indistinguishably from
/// "this artist has no logo".
pub fn artist_response(response: &Json, mbid: &str) -> Result<(), String> {
    match response.field_str("mbid_id") {
        Some(found) if crate::musicbrainz::same_id(&found, mbid) => Ok(()),
        Some(found) => Err(format!(
            "Fanart.tv answered for MusicBrainz id {found}, not {mbid}"
        )),
        None => Err(
            "Fanart.tv returned no artist identifier; the response was not an artist answer"
                .to_string(),
        ),
    }?;
    validate_arrays(
        response,
        &[
            "hdmusiclogo",
            "musiclogo",
            "artistthumb",
            "musicbanner",
            "artist4kbackground",
            "artistbackground",
            "albums",
        ],
    )?;
    if let Some(albums) = response.get("albums").and_then(Json::as_arr) {
        for album in albums {
            validate_arrays(album, &["albumcover", "cdart"])?;
        }
    }
    Ok(())
}

/// Refuses a response whose identity does not match the label requested.
pub fn label_response(response: &Json, mbid: &str) -> Result<(), String> {
    match response.field_str("id") {
        Some(found) if crate::musicbrainz::same_id(&found, mbid) => Ok(()),
        Some(found) => Err(format!(
            "Fanart.tv answered for MusicBrainz label id {found}, not {mbid}"
        )),
        None => Err(
            "Fanart.tv returned no label identifier; the response was not a label answer"
                .to_string(),
        ),
    }?;
    validate_arrays(response, &["musiclabel"])
}

/// Missing and empty pools are valid absences; unreadable entries are not.
fn validate_arrays(response: &Json, fields: &[&str]) -> Result<(), String> {
    for field in fields {
        let Some(value) = response.get(field) else {
            continue;
        };
        let Json::Arr(rows) = value else {
            return Err(format!("Fanart.tv returned no valid {field} array"));
        };
        // Album entries carry their release-group selector; image entries
        // carry an address. Discarding either would cache a false absence.
        let required = if *field == "albums" {
            "release_group_id"
        } else {
            "url"
        };
        if rows.iter().any(|row| {
            row.get(required).and_then(Json::as_str).is_none_or(|text| {
                text.trim().is_empty()
                    || (*field == "albums" && !crate::musicbrainz::valid_id(text))
            })
        }) {
            return Err(format!("Fanart.tv returned an unreadable {field} entry"));
        }
        if *field == "cdart" && rows.iter().any(|row| disc_number(row).is_none()) {
            return Err("Fanart.tv returned an unreadable disc number".into());
        }
    }
    Ok(())
}

/// One image the service knows of, and how well liked it is.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Thumb {
    url: String,
    likes: u32,
}

impl Thumb {
    fn from_row(row: &Json) -> Option<Self> {
        let url = row.field_str("url").filter(|url| !url.is_empty())?;
        let likes = row
            .field_str("likes")
            .and_then(|likes| likes.parse().ok())
            .unwrap_or(0);
        Some(Self { url, likes })
    }

    fn priority(&self, other: &Self) -> std::cmp::Ordering {
        other
            .likes
            .cmp(&self.likes)
            .then_with(|| self.url.cmp(&other.url))
    }
}

/// The most liked image under `field`, or `None` when it is empty or absent.
///
/// Ranked by `likes`, which is the only signal the service gives about which
/// of several submissions is the one people chose — the same role a score
/// plays for a search result, and unlike a search result these are not scored
/// against the question at all, only against each other.
fn best(response: &Json, field: &str) -> Option<Thumb> {
    response
        .get(field)
        .and_then(Json::as_arr)
        .unwrap_or(&[])
        .iter()
        .filter_map(Thumb::from_row)
        .min_by(Thumb::priority)
}

/// The most liked portrait the service holds for this artist, or `None`.
///
/// **`artistthumb` only.** Fanart.tv also serves banners, logos and backdrops
/// for the same artist, and those answer a different question — the wallpaper
/// behind a "now playing" screen, not "who is this". Bringing them in under
/// one function would ask a caller wanting a portrait to filter what should
/// never have been mixed together.
fn best_thumb(response: &Json) -> Option<Thumb> {
    best(response, "artistthumb")
}

/// The image address to download, or `None` when the service has nothing.
pub fn portrait_url(response: &Json) -> Option<String> {
    best_thumb(response).map(|thumb| thumb.url)
}

/// The artist's logo address to download, or `None` when the service has
/// none.
///
/// **`hdmusiclogo`, then `musiclogo`.** The two are the same submissions at
/// two resolutions, not two different pools to rank against each other — an
/// HD entry always wins over a standard one, however many likes the standard
/// one has, and `musiclogo` is only consulted when `hdmusiclogo` is empty.
pub fn logo_url(response: &Json) -> Option<String> {
    best(response, "hdmusiclogo")
        .or_else(|| best(response, "musiclogo"))
        .map(|thumb| thumb.url)
}

/// The artist's banner address to download, or `None` when the service has
/// none.
///
/// **`musicbanner`.** Unlike the logo, the service serves this at one
/// resolution only — there is no `hdmusicbanner` to prefer first.
pub fn banner_url(response: &Json) -> Option<String> {
    best(response, "musicbanner").map(|thumb| thumb.url)
}

/// The best artist background, preferring the native 4K pool.
///
/// Fanart.tv exposes 3840×2160 images separately from its 1920×1080
/// backgrounds.  They are alternative resolutions for the same use, so any
/// 4K image wins; likes only choose within one resolution.
pub fn background_url(response: &Json) -> Option<String> {
    best(response, "artist4kbackground")
        .or_else(|| best(response, "artistbackground"))
        .map(|thumb| thumb.url)
}

/// Fanart.tv artwork belonging to one MusicBrainz release group.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AlbumArtwork {
    /// The most liked album cover, when present.
    pub cover: Option<String>,
    /// The best image for each positive disc number, retaining gaps in disc order.
    pub discs: Vec<(u32, String)>,
}

fn disc_number(row: &Json) -> Option<u32> {
    match row.get("disc") {
        None => Some(1),
        Some(value) => value.as_str()?.parse().ok().filter(|disc| *disc > 0),
    }
}

/// Reads the album artwork embedded in an artist response from API v3.2.
///
/// Covers are interchangeable alternatives, hence one most-liked image.
/// Disc art is not: disc one and disc two depict different objects, so the
/// most-liked image for every distinct `disc` value is retained.
pub fn album_artwork(response: &Json, release_group: &str) -> Option<AlbumArtwork> {
    let mut albums = response
        .get("albums")?
        .as_arr()?
        .iter()
        .filter(|album| {
            album
                .get("release_group_id")
                .and_then(Json::as_str)
                .is_some_and(|id| crate::musicbrainz::same_id(id, release_group))
        })
        .peekable();
    albums.peek()?;
    let cover = albums
        .clone()
        .filter_map(|album| best(album, "albumcover"))
        .min_by(Thumb::priority)
        .map(|thumb| thumb.url);

    let mut discs = std::collections::BTreeMap::<u32, Thumb>::new();
    for row in albums.flat_map(|album| album.get("cdart").and_then(Json::as_arr).unwrap_or(&[])) {
        let (Some(disc), Some(candidate)) = (disc_number(row), Thumb::from_row(row)) else {
            continue;
        };
        match discs.get_mut(&disc) {
            Some(current) if candidate.priority(current).is_lt() => {
                *current = candidate;
            }
            Some(_) => {}
            None => {
                discs.insert(disc, candidate);
            }
        }
    }
    Some(AlbumArtwork {
        cover,
        discs: discs
            .into_iter()
            .map(|(disc, image)| (disc, image.url))
            .collect(),
    })
}

/// The record label's logo address, or `None` when it has none.
pub fn label_logo_url(response: &Json) -> Option<String> {
    best(response, "musiclabel").map(|thumb| thumb.url)
}

/// Confirm the returned label identity before choosing its artwork.
pub fn checked_label_logo_url(response: &Json, mbid: &str) -> Result<Option<String>, String> {
    label_response(response, mbid)?;
    Ok(label_logo_url(response))
}

/// What to tell somebody who has no application key.
///
/// Named separately from [`crate::acoustid::no_key`] rather than shared: the
/// two services, the two registration pages and the two variables are not the
/// same fact stated twice, and a reader following one must not be sent to
/// register at the other's address by an error message that forgot which it
/// was talking about.
///
/// States only the key itself, never who is affected: `--portraits` can fall
/// back to Wikidata and `--logos` cannot, so which artists a missing key
/// leaves untouched is a different sentence for each — one this function does
/// not know and must not guess at — and each pass says it in the line before
/// this one is printed.
pub fn no_key() -> String {
    format!(
        "\
Fanart.tv images need an application key, and none is set.

  1. Register at https://fanart.tv/get-an-api-key/
  2. export {KEY_VARIABLE}=<the key it gives you>"
    )
}

#[cfg(test)]
#[path = "fanarttv_tests.rs"]
mod tests;
